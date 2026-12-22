// SPDX-License-Identifier: LGPL-3.0-or-later

//! The `must-server` handler of a module built through the C API: calls the
//! application's C functions (callback mode) or queues requests for
//! `SECoP_S_getStoredCommand` (polling mode).

use std::collections::HashMap;
use std::ffi::{CString, c_int};
use std::ptr;
use std::sync::Arc;

use async_trait::async_trait;
use must_server::{CallResult, CheckResult, Ctx, HandlerResult, ModuleHandler, Reading};
use must_types::datainfo::CommandInfo;
use must_types::{DataInfo, ErrorClass, Mode, SecopError, Value, ValueError};
use serde_json::Value as Json;
use tokio::sync::{Mutex, oneshot};

use super::build::{CallFunction, CheckFunction, GetSet};
use super::codes::{action, to_secop};
use super::state;
use crate::variant::{self, clone_handle, destroy_handle, new_handle, shorten, take_handle};

/// An accessible of the module with what is needed to call the application.
pub(crate) enum Accessible {
    Parameter {
        /// `node:module:parameter`, as passed to the callbacks.
        full_name: CString,
        info: DataInfo,
        /// The value type, from which handles for the callbacks are made.
        proto: variant::Node,
        getter: Option<GetSet>,
        setter: Option<GetSet>,
        check: Option<CheckFunction>,
    },
    Command {
        full_name: CString,
        info: CommandInfo,
        argument: Option<variant::Node>,
        result: Option<variant::Node>,
        function: Option<CallFunction>,
        check: Option<CheckFunction>,
    },
}

/// The handler of a module built through the C API.
pub(crate) struct ShallModule {
    pub node: String,
    pub module: String,
    pub context: String,
    pub callbacks: bool,
    pub accessibles: HashMap<String, Accessible>,
    /// Held while a callback of the module runs, also after the node's timeout gave up on
    /// it: aborting a task does not stop a function on the blocking pool.
    pub gate: Arc<Mutex<()>>,
}

/// A value from the application: JSON text, a handle's node, or a value that is already
/// checked (from `SECoP_S_putCommandAnswerMatrix` or a confirmed `change`).
#[derive(Debug)]
pub(crate) enum AnswerValue {
    Json(Json),
    Node(variant::Node),
    Value(Value),
}

impl AnswerValue {
    /// The value of `info`, checked in report mode. A matrix in a node moves its bytes,
    /// and a checked value is not encoded; only JSON text is decoded from JSON.
    pub(crate) fn into_value(self, info: &DataInfo) -> Result<Value, (String, ValueError)> {
        match self {
            Self::Json(json) => info
                .decode(&json, Mode::Report)
                .map_err(|e| (shorten(&json), e)),
            // a matrix moves its bytes, so there is nothing left to show
            Self::Node(node) if matches!(info, DataInfo::Matrix(_)) => node
                .into_value_direct(info)
                .map_err(|e| ("a matrix".to_owned(), e)),
            Self::Node(node) => node
                .to_value_direct(info)
                .map_err(|e| (shorten(&node.export_value()), e)),
            Self::Value(value) => {
                // a matrix's shape is checked without encoding its bytes
                let fits = match (info, &value) {
                    (DataInfo::Matrix(m), Value::Matrix { len, data }) => {
                        m.check(len, data.len(), Mode::Report)
                    }
                    _ => info.encode(&value).map(|_| ()),
                };
                fits.map(|()| value)
                    .map_err(|e| ("the value".to_owned(), e))
            }
        }
    }

    /// The value as JSON, for an initial value or a `do` reply without result datainfo.
    /// `None` for a checked value that does not fit `info` (or without `info`).
    pub(crate) fn into_json(self, info: Option<&DataInfo>) -> Option<Json> {
        match self {
            Self::Json(json) => Some(json),
            Self::Node(node) => Some(node.export_value()),
            Self::Value(value) => info.and_then(|info| info.encode(&value).ok()),
        }
    }
}

/// The application's answer to a request, from a callback or `SECoP_S_putCommandAnswer`.
#[derive(Debug)]
pub(crate) struct Answer {
    pub code: c_int,
    pub value: Option<AnswerValue>,
    pub sigma: Option<Json>,
    pub t: f64,
}

impl Answer {
    /// The error of a negative code from the application of `context`.
    fn check(&self, context: &str, accessible: &str) -> Result<(), SecopError> {
        if self.code < 0 {
            Err(to_secop(self.code, context, accessible))
        } else {
            Ok(())
        }
    }

    fn timestamp(&self) -> Option<f64> {
        (self.t.is_finite() && self.t > 0.0).then_some(self.t)
    }

    fn reading(mut self, info: &DataInfo, context: &str, accessible: &str) -> HandlerResult {
        self.check(context, accessible)?;
        let value = self
            .value
            .take()
            .ok_or_else(|| internal(format!("{accessible}: the application returned no value")))?;
        let value = value.into_value(info).map_err(|(shown, e)| {
            internal(format!(
                "{accessible}: the application returned {shown}, which does not fit: {e}"
            ))
        })?;
        Ok(self.into_reading(value))
    }

    /// The result of a command, `None` for a command without result.
    fn result(&mut self, info: &CommandInfo, command: &str) -> Result<Option<Value>, SecopError> {
        let value = self.value.take();
        let not_fitting = |shown: &str, e: &ValueError| {
            internal(format!(
                "{command}: the application returned {shown}, which does not fit: {e}"
            ))
        };
        match (info.result(), value) {
            (Some(result), Some(value)) => value
                .into_value(result)
                .map(Some)
                .map_err(|(shown, e)| not_fitting(&shown, &e)),
            (_, value) => {
                let json = value
                    .and_then(|v| v.into_json(info.result()))
                    .unwrap_or(Json::Null);
                info.decode_result(&json)
                    .map_err(|e| not_fitting(&shorten(&json), &e))
            }
        }
    }

    fn into_reading(self, value: Value) -> Reading {
        let mut reading = Reading::new(value);
        if let Some(t) = self.timestamp() {
            reading = reading.at(t);
        }
        if let Some(e) = self.sigma {
            reading = reading.with_uncertainty(e);
        }
        reading
    }
}

fn internal(message: impl Into<String>) -> SecopError {
    SecopError::new(ErrorClass::InternalError, message)
}

fn missing(what: &str, accessible: &str) -> SecopError {
    SecopError::new(
        ErrorClass::NotImplemented,
        format!("{accessible}: no {what} function was registered"),
    )
}

/// A `null` value, which SHALL passes for absent command arguments and results.
fn null() -> variant::Node {
    variant::Node::from_json(&Json::Null).expect("null is a value")
}

/// Calls a getter (without `limits`) or setter with a handle holding `value`.
fn call_getset(
    function: GetSet,
    name: &CString,
    value: variant::Node,
    limits: Option<&LimitCheck>,
) -> Result<Answer, SecopError> {
    let handle = new_handle(value);
    check_last(limits, handle)?;
    let with_sigma = limits.is_none();
    let mut data = handle;
    let mut sigma = ptr::null_mut();
    let mut code: c_int = 0;
    let mut t = f64::NAN;
    let sigma_ptr = if with_sigma {
        &raw mut sigma
    } else {
        ptr::null_mut()
    };
    // SAFETY: an application function with SHALL's getter/setter signature; the name and
    // all out pointers are valid for the duration of the call
    unsafe {
        function(
            name.as_ptr(),
            &raw mut code,
            &raw mut data,
            sigma_ptr,
            &raw mut t,
        );
    };
    Ok(collect(code, handle, data, sigma, t))
}

/// Calls a command function.
fn call_function(
    function: CallFunction,
    name: &CString,
    argument: variant::Node,
    result: variant::Node,
) -> Answer {
    let argument = new_handle(argument);
    let handle = new_handle(result);
    let mut data = handle;
    let mut code: c_int = 0;
    let mut t = f64::NAN;
    // SAFETY: an application function with SHALL's command signature; the name, the
    // argument and all out pointers are valid for the duration of the call
    unsafe {
        function(
            name.as_ptr(),
            argument,
            &raw mut code,
            &raw mut data,
            &raw mut t,
        );
    };
    destroy_handle(argument);
    collect(code, handle, data, ptr::null_mut(), t)
}

/// Calls a check function with a handle holding `value` (NULL for a command without
/// argument); only its code counts.
fn call_check(
    function: CheckFunction,
    name: &CString,
    value: Option<variant::Node>,
    limits: Option<&LimitCheck>,
) -> Result<Answer, SecopError> {
    let handle = value.map_or(ptr::null_mut(), new_handle);
    check_last(limits, handle)?;
    let mut code: c_int = 0;
    // SAFETY: an application function with the `SECoP_S_checkFunction` signature; the
    // name, the value and the out pointer are valid for the duration of the call
    unsafe { function(name.as_ptr(), handle, &raw mut code) };
    destroy_handle(handle);
    Ok(Answer {
        code,
        value: None,
        sigma: None,
        t: f64::NAN,
    })
}

/// A value for the application: `value` of `info` in a copy of the type `proto`. A
/// matrix moves its bytes; other values go through JSON.
fn to_variant(
    proto: &variant::Node,
    value: Value,
    info: &DataInfo,
    accessible: &str,
) -> Result<variant::Node, SecopError> {
    proto
        .with_value_direct(value, info)
        .map_err(|e| internal(format!("{accessible}: {e}")))
}

/// Reads the results of a call and frees the handles: the one passed in, and the ones the
/// application may have put in its place (the library owns them, as in SHALL). The
/// value's node is taken out of its handle, so a matrix's bytes are not copied.
fn collect(
    code: c_int,
    passed: *mut variant::CSECoPbaseType,
    data: *mut variant::CSECoPbaseType,
    sigma: *mut variant::CSECoPbaseType,
    t: f64,
) -> Answer {
    let sigma_json = if sigma == data {
        clone_handle(sigma).map(|n| n.export_value())
    } else {
        take_handle(sigma).map(|n| n.export_value())
    };
    let answer = Answer {
        code,
        value: take_handle(data).map(AnswerValue::Node),
        sigma: sigma_json,
        t,
    };
    destroy_handle(passed);
    answer
}

/// Checks a requested value against the dynamic limits once more, right before the
/// application gets it: it may have waited for a call that outlived its timeout, or for a
/// lock.
struct LimitCheck {
    ctx: Ctx,
    accessible: String,
    /// The value, if it is a number; only those have dynamic limits.
    value: Option<Value>,
}

impl LimitCheck {
    fn new(ctx: &Ctx, accessible: &str, value: &Value) -> Self {
        Self {
            ctx: ctx.clone(),
            accessible: accessible.to_owned(),
            value: matches!(value, Value::Double(_) | Value::Int(_) | Value::Scaled(_))
                .then(|| value.clone()),
        }
    }

    fn run(&self) -> Result<(), SecopError> {
        match &self.value {
            Some(value) => self.ctx.check_limits(&self.accessible, value),
            None => Ok(()),
        }
    }
}

/// The last step before a call of the application, after `handle` was made (which may wait
/// for a lock): runs `limits` and frees the handle if the call must not start.
fn check_last(
    limits: Option<&LimitCheck>,
    handle: *mut variant::CSECoPbaseType,
) -> Result<(), SecopError> {
    limits.map_or(Ok(()), LimitCheck::run).inspect_err(|_| {
        destroy_handle(handle);
    })
}

impl ShallModule {
    /// Runs a call of the application on tokio's blocking pool, so a slow function does not
    /// stall the node, once the module's previous call has returned. The node's timeout can
    /// drop this while it waits for the gate: the call never starts and takes no thread.
    /// `call` may still refuse to call the application, for what changed in the meantime.
    async fn blocking(
        &self,
        call: impl FnOnce() -> Result<Answer, SecopError> + Send + 'static,
    ) -> Result<Answer, SecopError> {
        let gate = Arc::clone(&self.gate).lock_owned().await;
        tokio::task::spawn_blocking(move || {
            let _gate = gate;
            call()
        })
        .await
        .map_err(|e| internal(format!("the application's function failed: {e}")))?
    }

    /// Queues a request for `SECoP_S_getStoredCommand`, if its value is within `limits`, and
    /// waits for its answer.
    async fn request(
        &self,
        action: c_int,
        accessible: &str,
        value: Option<variant::Node>,
        limits: Option<LimitCheck>,
    ) -> Result<Answer, SecopError> {
        let (reply, answer) = oneshot::channel();
        let id = state::enqueue(
            &self.context,
            state::Pending {
                node: self.node.clone(),
                module: self.module.clone(),
                accessible: accessible.to_owned(),
                action,
                value,
                reply,
            },
            || limits.as_ref().map_or(Ok(()), LimitCheck::run),
        )?
        .ok_or_else(|| internal("the application has finished using the library"))?;
        // also when the node's timeout drops this future first
        let _queued = state::Queued(id);
        let timeout = state::poll_timeout();
        match tokio::time::timeout(timeout, answer).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(_)) => Err(internal(format!("{accessible}: the request was dropped"))),
            Err(_) => Err(SecopError::new(
                ErrorClass::TimeoutError,
                format!(
                    "{accessible}: no answer from the application within {} s",
                    timeout.as_secs_f64()
                ),
            )),
        }
    }
}

#[async_trait]
impl ModuleHandler for ShallModule {
    fn implementation(&self) -> String {
        "MUST SHALL-compatible C API".to_owned()
    }

    async fn read(&self, _ctx: &Ctx, parameter: &str) -> HandlerResult {
        let Some(Accessible::Parameter {
            full_name,
            info,
            proto,
            getter,
            ..
        }) = self.accessibles.get(parameter)
        else {
            return Err(SecopError::new(ErrorClass::NoSuchParameter, parameter));
        };
        let answer = if self.callbacks {
            let getter = getter.ok_or_else(|| missing("getter", parameter))?;
            let (name, value) = (full_name.clone(), proto.clone());
            self.blocking(move || call_getset(getter, &name, value, None))
                .await?
        } else {
            self.request(action::READ, parameter, None, None).await?
        };
        answer.reading(info, &self.context, parameter)
    }

    async fn change(&self, ctx: &Ctx, parameter: &str, value: Value) -> HandlerResult {
        let Some(Accessible::Parameter {
            full_name,
            info,
            proto,
            setter,
            ..
        }) = self.accessibles.get(parameter)
        else {
            return Err(SecopError::new(ErrorClass::NoSuchParameter, parameter));
        };
        // the requested value, for an answer without value
        let requested = (!self.callbacks).then(|| value.clone());
        let limits = LimitCheck::new(ctx, parameter, &value);
        let node = to_variant(proto, value, info, parameter)?;
        let answer = if self.callbacks {
            let setter = setter.ok_or_else(|| missing("setter", parameter))?;
            let name = full_name.clone();
            self.blocking(move || call_getset(setter, &name, node, Some(&limits)))
                .await?
        } else {
            let mut answer = self
                .request(action::CHANGE, parameter, Some(node), Some(limits))
                .await?;
            // an answer without value confirms the requested one
            if answer.value.is_none() {
                answer.value = requested.map(AnswerValue::Value);
            }
            answer
        };
        answer.reading(info, &self.context, parameter)
    }

    async fn call(&self, _ctx: &Ctx, command: &str, argument: Option<Value>) -> CallResult {
        let Some(Accessible::Command {
            full_name,
            info,
            argument: argument_type,
            result: result_type,
            function,
            ..
        }) = self.accessibles.get(command)
        else {
            return Err(SecopError::new(ErrorClass::NoSuchCommand, command));
        };
        let argument = argument_variant(info, argument_type.as_ref(), argument, command)?;
        let answer = if self.callbacks {
            let function = function.ok_or_else(|| missing("command", command))?;
            let name = full_name.clone();
            let result = result_type.clone().unwrap_or_else(null);
            let argument = argument.unwrap_or_else(null);
            self.blocking(move || Ok(call_function(function, &name, argument, result)))
                .await?
        } else {
            self.request(action::DO, command, argument, None).await?
        };
        let mut answer = answer;
        answer.check(&self.context, command)?;
        let result = answer.result(info, command)?;
        Ok(result.map(|value| answer.into_reading(value)))
    }

    async fn check(&self, ctx: &Ctx, accessible: &str, value: Option<Value>) -> CheckResult {
        let limits = value
            .as_ref()
            .map(|value| LimitCheck::new(ctx, accessible, value));
        let (full_name, node, function) = match self.accessibles.get(accessible) {
            Some(Accessible::Parameter {
                full_name,
                info,
                proto,
                check,
                ..
            }) => {
                let value = value.ok_or_else(|| internal(format!("{accessible}: no value")))?;
                (
                    full_name,
                    Some(to_variant(proto, value, info, accessible)?),
                    check,
                )
            }
            Some(Accessible::Command {
                full_name,
                info,
                argument: argument_type,
                check,
                ..
            }) => {
                let node = argument_variant(info, argument_type.as_ref(), value, accessible)?;
                (full_name, node, check)
            }
            None => return Err(SecopError::new(ErrorClass::NoSuchParameter, accessible)),
        };
        // the answer's value, if any, is ignored: `checked` sends the checked value back
        let answer = if self.callbacks {
            let function = function.ok_or_else(|| missing("check", accessible))?;
            let name = full_name.clone();
            self.blocking(move || call_check(function, &name, node, limits.as_ref()))
                .await?
        } else {
            self.request(action::CHECK, accessible, node, limits)
                .await?
        };
        answer.check(&self.context, accessible)
    }
}

/// The argument of a command for the application: `None` for a command without argument.
fn argument_variant(
    info: &CommandInfo,
    proto: Option<&variant::Node>,
    value: Option<Value>,
    command: &str,
) -> Result<Option<variant::Node>, SecopError> {
    match (proto, info.argument(), value) {
        (Some(proto), Some(argument), Some(value)) => {
            to_variant(proto, value, argument, &format!("{command}: argument")).map(Some)
        }
        _ => Ok(None),
    }
}
