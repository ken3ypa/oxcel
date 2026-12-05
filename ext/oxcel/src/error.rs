use magnus::{prelude::*, Error, ExceptionClass, Ruby};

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
