//! 将借用输入的 PROP 声明一次性投影到 Python。直接映射只需读取事件对。

use league_tools_core::bin;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;

type Unit<'a> = (&'a str, Vec<(&'a str, u32)>, Vec<&'a str>);
type Music<'a> = ([&'a str; bin::MUSIC_FIELDS.len()], Vec<(u32, &'a str)>);
type Group<'a> = (Vec<Unit<'a>>, Option<Music<'a>>);
type Parsed<'a> = (bool, Vec<&'a str>, Vec<Group<'a>>, Vec<(usize, String)>);

#[pyfunction]
fn parse_bin<'a>(py: Python<'_>, data: &'a [u8], strict: bool) -> PyResult<Parsed<'a>> {
    let parsed = py.detach(|| bin::parse(data, strict));
    // 非一对一小写映射沿用 str_fnv_32 的 TypeError，即使调用方允许读取不完整的 PROP。
    if let Some(issue) = parsed
        .diagnostics
        .iter()
        .find(|issue| issue.kind == bin::DiagnosticKind::EventName)
    {
        return Err(PyTypeError::new_err(format!(
            "EVENTS @ {}: {}",
            issue.offset, issue.reason
        )));
    }
    let groups = parsed
        .groups
        .into_iter()
        .map(|group| {
            let units = group
                .bank_units
                .into_iter()
                .map(|unit| (unit.category, unit.events, unit.bank_path))
                .collect();
            let music = group
                .music
                .map(|music| (music.fields, music.unknown_fields));
            (units, music)
        })
        .collect();
    let issues = parsed
        .diagnostics
        .into_iter()
        .map(|err| (err.offset, err.reason))
        .collect();
    Ok((parsed.is_skin, parsed.theme_music, groups, issues))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(parse_bin, m)?)
}
