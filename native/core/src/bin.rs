//! 从 PROP 的各条记录提取音频声明。所有字符串借用调用者的输入，保留原文、顺序与重复项。

use crate::hash::fnv_32;
use alloc::{format, string::String, vec::Vec};

const SKIN: u32 = 0x8f7b194f;
const THEME: u32 = 0x53ad3c01;
const TAGS: u32 = 0xd65bac4d;
const BANKS: u32 = 0xf8f29f92;
const UNIT: u32 = 0xa4416515;
const NAME: u32 = 0x8d39bde6;
const PATHS: u32 = 0x2a21ad00;
const EVENTS: u32 = 0x12d8e384;
const VOICE_OVER: u32 = 0x3b13aa4b;
const ASYNCHRONE: u32 = 0xa8a558ff;
const MUSIC: u32 = 0x9f9c4fd4;
const MUSIC_PROPERTIES: u32 = 0x6630947b;
const STRING: u8 = 0x10;
const BOOL: u8 = 0x01;

/// 顺序对应 MusicData 的已知字段。未知字段保留原始键。
pub const MUSIC_FIELDS: [&str; 9] = [
    "theme_music_id",
    "theme_music_transition_id",
    "legacy_theme_music_id",
    "legacy_theme_music_transition_id",
    "victory_music_id",
    "defeat_music_id",
    "victory_banner_sound",
    "defeat_banner_sound",
    "ambient_event",
];
const MUSIC_KEYS: [u32; MUSIC_FIELDS.len()] = [
    0xeda78f54, 0x8cd28ecb, 0xecc0e697, 0x4fd5971c, 0xd25da809, 0x47f3fb40, 0x73f9c3e6, 0x27f7a183,
    0x3fda1a59,
];

#[derive(Default)]
pub struct Bin<'a> {
    pub is_skin: bool,
    pub theme_music: Vec<&'a str>,
    pub groups: Vec<AudioGroup<'a>>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Default)]
pub struct AudioGroup<'a> {
    pub bank_units: Vec<BankUnit<'a>>,
    pub music: Option<MusicData<'a>>,
}

#[derive(Default)]
pub struct BankUnit<'a> {
    pub category: &'a str,
    pub bank_path: Vec<&'a str>,
    pub events: Vec<(&'a str, u32)>,
}

#[derive(Default)]
pub struct MusicData<'a> {
    pub fields: [&'a str; MUSIC_FIELDS.len()],
    pub unknown_fields: Vec<(u32, &'a str)>,
}

#[derive(Debug)]
pub struct Diagnostic {
    pub offset: usize,
    pub reason: String,
    pub kind: DiagnosticKind,
}

/// 单字符映射失败由旧版接口单独报告，调用者可区别于破损的 PROP 声明。
#[derive(Debug, PartialEq, Eq)]
pub enum DiagnosticKind {
    Format,
    EventName,
}

impl Diagnostic {
    fn at(offset: usize, reason: impl Into<String>) -> Self {
        Self {
            offset,
            reason: reason.into(),
            kind: DiagnosticKind::Format,
        }
    }
}

type Read<T> = Result<T, Diagnostic>;

struct Cursor<'a> {
    pos: usize,
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn end(&self) -> usize {
        self.pos + self.rest.len()
    }

    fn bounds(&self, n: u64) -> Diagnostic {
        Diagnostic::at(
            self.pos,
            format!("读取 {n} 字节超出区间末尾 {}", self.end()),
        )
    }

    fn take(&mut self, n: usize) -> Read<&'a [u8]> {
        let (bytes, rest) = self
            .rest
            .split_at_checked(n)
            .ok_or_else(|| self.bounds(n as u64))?;
        self.rest = rest;
        self.pos += n;
        Ok(bytes)
    }

    fn fixed<const N: usize>(&mut self) -> Read<[u8; N]> {
        let (bytes, rest) = self
            .rest
            .split_first_chunk::<N>()
            .ok_or_else(|| self.bounds(N as u64))?;
        self.rest = rest;
        self.pos += N;
        Ok(*bytes)
    }

    fn u8(&mut self) -> Read<u8> {
        Ok(self.fixed::<1>()?[0])
    }

    fn u16(&mut self) -> Read<u16> {
        Ok(u16::from_le_bytes(self.fixed()?))
    }

    fn u32(&mut self) -> Read<u32> {
        Ok(u32::from_le_bytes(self.fixed()?))
    }

    fn expect(&mut self, bytes: &[u8], label: &str) -> Read<()> {
        let start = self.pos;
        if self.take(bytes.len())? != bytes {
            return Err(Diagnostic::at(start, format!("{label} 标记或类型不符")));
        }
        Ok(())
    }

    fn object(&mut self, key: u32, label: &str) -> Read<()> {
        let [a, b, c, d] = key.to_le_bytes();
        self.expect(&[0x83, a, b, c, d], label)
    }

    /// 原生构建一次筛 16 个起点的末字节，再核对完整标记。保留 3 字节交叠，不漏跨块命中。
    fn find_pos(&self, marker: [u8; 4]) -> Option<usize> {
        let mut bytes = self.rest;
        if !cfg!(target_arch = "wasm32") {
            while let Some(block) = bytes.first_chunk::<19>() {
                // 按位或避免短路，允许编译器向量化。在 Wasm 上只编入末尾的标量查找。
                let hit = block[3..]
                    .iter()
                    .fold(false, |hit, &b| hit | (b == marker[3]));
                if hit {
                    if let Some(pos) = block.windows(4).position(|w| w == marker) {
                        return Some(self.rest.len() - bytes.len() + pos);
                    }
                }
                bytes = &bytes[16..];
            }
        }
        let pos = bytes.windows(4).position(|w| w == marker)?;
        Some(self.rest.len() - bytes.len() + pos)
    }

    /// 查找范围始终限制在当前 PROP 条目中。
    fn find(&mut self, key: u32) -> bool {
        if let Some(pos) = self.find_pos(key.to_le_bytes()) {
            self.rest = &self.rest[pos + 4..];
            self.pos += pos + 4;
            true
        } else {
            false
        }
    }

    fn string(&mut self) -> Read<&'a str> {
        let size = usize::from(self.u16()?);
        let start = self.pos;
        core::str::from_utf8(self.take(size)?)
            .map_err(|err| Diagnostic::at(start + err.valid_up_to(), "无效 UTF-8"))
    }

    /// 只有允许交付部分结果的外层容器可以截到父区间。单个声明必须完整。
    fn section(&mut self, label: &str, recover: Option<&mut Vec<Diagnostic>>) -> Read<Self> {
        let mut size = self.u32()? as usize;
        let pos = self.pos;
        if size > self.rest.len() {
            let end = pos as u64 + size as u64;
            let issue = Diagnostic::at(
                pos - 4,
                format!("{label} 声明末尾 {end} 超出父区间 {}", self.end()),
            );
            let Some(issues) = recover else {
                return Err(issue);
            };
            issues.push(issue);
            size = self.rest.len();
        }
        Ok(Self {
            pos,
            rest: self.take(size)?,
        })
    }

    fn finish(&self, label: &str) -> Read<()> {
        if !self.rest.is_empty() {
            return Err(Diagnostic::at(
                self.pos,
                format!("{label} 计数与长度不符，剩余 {} 字节", self.rest.len()),
            ));
        }
        Ok(())
    }

    /// 共用同一份边界检查，避免在 Wasm 中按字段重复编入读取循环。
    fn strings(
        &mut self,
        label: &str,
        accept: &mut dyn FnMut(&'a str, usize) -> Read<()>,
    ) -> Read<()> {
        self.expect(&[0x80, STRING], label)?;
        let mut values = self.section(label, None)?;
        for _ in 0..values.u32()? {
            let text = values.string()?;
            accept(text, values.pos - text.len())?;
        }
        values.finish(label)
    }

    fn unit(mut self) -> Read<BankUnit<'a>> {
        let mut unit = BankUnit::default();
        for _ in 0..self.u16()? {
            match self.u32()? {
                NAME => {
                    self.expect(&[STRING], "NAME")?;
                    unit.category = self.string()?;
                }
                PATHS => self.strings("BANK_PATH", &mut |path, _| {
                    unit.bank_path.push(path);
                    Ok(())
                })?,
                EVENTS => self.strings("EVENTS", &mut |name, pos| {
                    let key = fnv_32(name).map_err(|reason| Diagnostic {
                        offset: pos,
                        reason: reason.into(),
                        kind: DiagnosticKind::EventName,
                    })?;
                    unit.events.push((name, key));
                    Ok(())
                })?,
                VOICE_OVER | ASYNCHRONE => {
                    self.expect(&[BOOL], "BOOL")?;
                    if self.u8()? > 1 {
                        return Err(Diagnostic::at(self.pos - 1, "布尔值无效"));
                    }
                }
                key => {
                    return Err(Diagnostic::at(
                        self.pos - 4,
                        format!("未知 BANK_UNIT 字段 0x{key:08x}"),
                    ))
                }
            }
        }
        self.finish("BANK_UNIT")?;
        if unit.category.is_empty() {
            return Err(Diagnostic::at(self.pos, "BANK_UNIT 缺少名称"));
        }
        Ok(unit)
    }

    fn music(&mut self) -> Read<MusicData<'a>> {
        self.object(MUSIC_PROPERTIES, "MUSIC")?;
        let mut fields = self.section("MUSIC", None)?;
        let mut result = MusicData::default();
        for _ in 0..fields.u16()? {
            let key = fields.u32()?;
            fields.expect(&[STRING], "MUSIC 字段")?;
            let value = fields.string()?;
            if let Some(index) = MUSIC_KEYS.iter().position(|&k| k == key) {
                result.fields[index] = value;
            } else {
                result.unknown_fields.push((key, value));
            }
        }
        fields.finish("MUSIC")?;
        Ok(result)
    }
}

impl<'a> Bin<'a> {
    fn banks(&mut self, reader: &mut Cursor<'a>, strict: bool) -> Read<&mut AudioGroup<'a>> {
        if !matches!(reader.u8()?, 0x80 | 0x81) || reader.u8()? != 0x83 {
            return Err(Diagnostic::at(reader.pos - 1, "BANK_UNITS 容器类型不符"));
        }
        let mut units = reader.section("BANK_UNITS", (!strict).then_some(&mut self.diagnostics))?;
        let group = self.groups.push_mut(AudioGroup::default());
        for _ in 0..units.u32()? {
            units.expect(&UNIT.to_le_bytes(), "BANK_UNIT")?;
            let unit = units.section("BANK_UNIT", None)?;
            match unit.unit() {
                Ok(item) => group.bank_units.push(item),
                Err(err) if !strict => self.diagnostics.push(err),
                Err(err) => return Err(err),
            }
        }
        units.finish("BANK_UNITS")?;
        Ok(group)
    }

    fn theme(&mut self, reader: &mut Cursor<'a>) -> Read<()> {
        let start = self.theme_music.len();
        let result = reader.strings("THEME_MUSIC", &mut |name, _| {
            self.theme_music.push(name);
            Ok(())
        });
        if result.is_err() {
            self.theme_music.truncate(start);
        }
        result
    }

    fn audio(&mut self, mut item: Cursor<'a>, strict: bool) -> Read<()> {
        item.take(4)?;
        let fields = item.u16()?;
        if usize::from(fields) * 5 > item.rest.len() || (fields == 0 && !item.rest.is_empty()) {
            return Err(Diagnostic::at(item.pos - 2, "PROP 字段数越界"));
        }
        if item.find(SKIN) {
            self.is_skin = true;
            item.object(SKIN, "SkinAudioProperties")?;
            let mut audio = item.section(
                "SkinAudioProperties",
                (!strict).then_some(&mut self.diagnostics),
            )?;
            for _ in 0..audio.u16()? {
                match audio.u32()? {
                    TAGS => audio.strings("TAG_EVENT_LIST", &mut |_, _| Ok(()))?,
                    THEME => self.theme(&mut audio)?,
                    BANKS => {
                        self.banks(&mut audio, strict)?;
                    }
                    key => {
                        return Err(Diagnostic::at(
                            audio.pos - 4,
                            format!("未知皮肤音频字段 0x{key:08x}"),
                        ))
                    }
                }
            }
            audio.finish("SkinAudioProperties")?;
            // 交互音乐也可作为皮肤记录中的独立字段出现。
            if item.find(THEME) {
                self.theme(&mut item)?;
            }
        } else {
            let start = item.pos;
            while item.find(BANKS) {
                let first = item.pos - 4 == start;
                let group = self.banks(&mut item, strict)?;
                let music = item.rest.starts_with(&MUSIC.to_le_bytes());
                if music {
                    item.take(4)?;
                    group.music = Some(item.music()?);
                }
                if first && item.rest.is_empty() && fields != 1 + u16::from(music) {
                    return Err(Diagnostic::at(start - 2, "音频条目字段数与长度不符"));
                }
            }
        }
        Ok(())
    }

    fn prop(&mut self, mut reader: Cursor<'a>, strict: bool) -> Read<()> {
        reader.expect(b"PROP", "PROP")?;
        let version = reader.u32()?;
        if !(1..=3).contains(&version) {
            return Err(Diagnostic::at(4, format!("不支持的 PROP 版本 {version}")));
        }
        if version >= 2 {
            for _ in 0..reader.u32()? {
                reader.string()?;
            }
        }
        let count = reader.u32()?;
        let table_len = u64::from(count) * 4;
        reader.take(usize::try_from(table_len).map_err(|_| reader.bounds(table_len))?)?;
        for _ in 0..count {
            let item = reader.section("PROP 条目", (!strict).then_some(&mut self.diagnostics))?;
            if let Err(err) = self.audio(item, strict) {
                if strict {
                    return Err(err);
                }
                self.diagnostics.push(err);
            }
        }
        reader.finish("PROP")
    }
}

/// 严格模式遇到首个错误就停止。容错模式仅在已知边界处继续，保留可用的完整单元。
pub fn parse(data: &[u8], strict: bool) -> Bin<'_> {
    let mut parsed = Bin::default();
    if let Err(err) = parsed.prop(Cursor { pos: 0, rest: data }, strict) {
        parsed.diagnostics.push(err);
    }
    parsed
}
