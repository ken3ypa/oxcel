use std::collections::HashMap;

use magnus::{
    prelude::*, r_hash::ForEach, Error, Float, Integer, RArray, RHash, RString, Ruby, Value,
};
use oxcel_core::template::{
    normalize_template_float, render_template_pure, TemplateError, TemplateVal,
};

use crate::error::{file_err, oxcel_err};
use crate::gvl::without_gvl_checked;

fn value_to_template_val(ruby: &Ruby, val: Value) -> Result<TemplateVal, Error> {
    if val.is_nil() {
        return Ok(TemplateVal::Empty);
    }
    if val.is_kind_of(ruby.class_true_class()) {
        return Ok(TemplateVal::Bool(true));
    }
    if val.is_kind_of(ruby.class_false_class()) {
        return Ok(TemplateVal::Bool(false));
    }
    if let Some(int_val) = Integer::from_value(val) {
        if let Ok(i) = int_val.to_i64() {
            return Ok(TemplateVal::Int(i));
        }
        let bits: usize = val.funcall("bit_length", ())?;
        if bits <= 1023 {
            let num: f64 = val.funcall("to_f", ())?;
            if num.is_finite() {
                return Ok(normalize_template_float(num));
            }
        }
        let s: String = val.funcall("to_s", ())?;
        return Ok(TemplateVal::Str(s));
    }
    if let Some(flt_val) = Float::from_value(val) {
        return Ok(normalize_template_float(flt_val.to_f64()));
    }
    if val.is_kind_of(ruby.class_numeric()) {
        if let Ok(num) = val.funcall::<_, _, f64>("to_f", ()) {
            return Ok(normalize_template_float(num));
        }
    }
    let s: String = val.funcall("to_s", ())?;
    Ok(TemplateVal::Str(s))
}

pub fn render_template_bytes(
    ruby: &Ruby,
    template_bytes: RString,
    scalars_hash: RHash,
    tables_hash: RHash,
    escape_formulas: bool,
) -> Result<RString, Error> {
    // SAFETY: We hold Ruby's GVL and immediately copy the bytes into an owned Vec<u8>.
    let raw_bytes = unsafe { template_bytes.as_slice().to_vec() };

    let mut scalars: HashMap<String, TemplateVal> = HashMap::new();
    scalars_hash.foreach(|k: String, v: Value| {
        scalars.insert(k, value_to_template_val(ruby, v)?);
        Ok(ForEach::Continue)
    })?;

    let mut tables: HashMap<String, Vec<HashMap<String, TemplateVal>>> = HashMap::new();
    tables_hash.foreach(|table_name: String, rows_val: Value| {
        let rows_arr = RArray::from_value(rows_val).ok_or_else(|| {
            Error::new(
                ruby.exception_type_error(),
                format!("template table {table_name:?} must be an Array of Hashes"),
            )
        })?;
        let mut parsed_rows = Vec::with_capacity(rows_arr.len());
        for row_val in rows_arr {
            let row_hash = RHash::from_value(row_val).ok_or_else(|| {
                Error::new(
                    ruby.exception_type_error(),
                    format!("each row in template table {table_name:?} must be a Hash"),
                )
            })?;
            let mut row_map = HashMap::new();
            row_hash.foreach(|col_k: String, col_v: Value| {
                row_map.insert(col_k, value_to_template_val(ruby, col_v)?);
                Ok(ForEach::Continue)
            })?;
            parsed_rows.push(row_map);
        }
        tables.insert(table_name, parsed_rows);
        Ok(ForEach::Continue)
    })?;

    let output = without_gvl_checked(ruby, move || {
        render_template_pure(raw_bytes, &scalars, &tables, escape_formulas)
    })?
    .map_err(|err| match err {
        TemplateError::InvalidZip(_) => file_err(ruby, err.to_string()),
        TemplateError::Render(_) => oxcel_err(ruby, err.to_string()),
    })?;

    Ok(ruby.str_from_slice(&output))
}
