use magnus::{prelude::*, Error, ExceptionClass, Ruby, Value};
use oxcel_core::value::{LargeIntegerPolicy, TruncatePolicy};

pub fn oxcel_error_class(ruby: &Ruby, name: &str) -> ExceptionClass {
    ruby.class_object()
        .const_get::<_, magnus::RModule>("Oxcel")
        .and_then(|m| m.const_get::<_, ExceptionClass>(name))
        .unwrap_or_else(|_| ruby.exception_runtime_error())
}

pub fn oxcel_err(ruby: &Ruby, msg: impl Into<String>) -> Error {
    Error::new(oxcel_error_class(ruby, "Error"), msg.into())
}

pub fn file_err(ruby: &Ruby, msg: impl Into<String>) -> Error {
    Error::new(oxcel_error_class(ruby, "FileError"), msg.into())
}

pub fn closed_err(ruby: &Ruby, msg: impl Into<String>) -> Error {
    Error::new(oxcel_error_class(ruby, "ClosedWorkbookError"), msg.into())
}

pub fn data_loss_err(ruby: &Ruby, msg: impl Into<String>) -> Error {
    Error::new(oxcel_error_class(ruby, "DataLossError"), msg.into())
}

pub fn emit_warning(ruby: &Ruby, msg: &str) -> Result<(), Error> {
    let _: Value = ruby.module_kernel().funcall("warn", (msg,))?;
    Ok(())
}

pub fn parse_large_integer_policy(ruby: &Ruby, mode: &str) -> Result<LargeIntegerPolicy, Error> {
    match mode {
        "float" => Ok(LargeIntegerPolicy::Float),
        "string" => Ok(LargeIntegerPolicy::String),
        "raise" => Ok(LargeIntegerPolicy::Raise),
        other => Err(Error::new(
            ruby.exception_arg_error(),
            format!(
                "invalid large_integers policy: {other:?} (expected :float, :string, or :raise)"
            ),
        )),
    }
}

pub fn parse_truncate_policy(ruby: &Ruby, mode: &str) -> Result<TruncatePolicy, Error> {
    match mode {
        "truncate" => Ok(TruncatePolicy::Truncate),
        "warn" => Ok(TruncatePolicy::Warn),
        "raise" => Ok(TruncatePolicy::Raise),
        other => Err(Error::new(
            ruby.exception_arg_error(),
            format!("invalid on_truncate policy: {other:?} (expected :truncate, :warn, or :raise)"),
        )),
    }
}

pub fn cell_error_value(ruby: &Ruby, code: &str) -> Result<Value, Error> {
    if let Ok(oxcel_mod) = ruby.class_object().const_get::<_, magnus::RModule>("Oxcel") {
        if let Ok(error_value_cls) = oxcel_mod.const_get::<_, magnus::RClass>("ErrorValue") {
            return error_value_cls.funcall("new", (code,));
        }
    }
    Ok(ruby.str_new(code).as_value())
}
