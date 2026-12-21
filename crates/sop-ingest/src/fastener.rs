//! 只从零件称谓和 STEP 产品属性提取候选，不读取形状或判定配合。

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Screw,
    /// 螺钉与垫圈按同一产品定义提供，不拆分计件。
    ScrewAssembly,
    Bolt,
    Stud,
    Pin,
    Washer,
    Nut,
    Spacer,
}

impl Role {
    pub fn has_shaft(self) -> bool {
        matches!(
            self,
            Self::Screw | Self::ScrewAssembly | Self::Bolt | Self::Stud | Self::Pin
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidence {
    Missing,
    One(Role),
    Conflict { shaft_hint: bool },
}

impl Evidence {
    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Missing, e) | (e, Self::Missing) => e,
            (Self::One(a), Self::One(b)) if a == b => self,
            _ => Self::Conflict {
                shaft_hint: self.shaft_hint() || other.shaft_hint(),
            },
        }
    }

    pub fn shaft_hint(self) -> bool {
        match self {
            Self::One(role) => role.has_shaft(),
            Self::Conflict { shaft_hint } => shaft_hint,
            Self::Missing => false,
        }
    }

    pub fn single(self) -> Option<Role> {
        match self {
            Self::One(r) => Some(r),
            _ => None,
        }
    }
}

/// 只认明确的机械称谓，不从尺寸和安装特征推断类别。
pub fn role(text: &str) -> Option<Role> {
    evidence(text).single()
}

fn evidence(text: &str) -> Evidence {
    use Role::*;
    let text = text.to_ascii_lowercase();
    let mut found = Evidence::Missing;
    const NAMES: &[(Role, &[&str])] = &[
        (Screw, &["螺钉", "螺丝"]),
        (Bolt, &["螺栓"]),
        (Stud, &["螺柱"]),
        (
            Pin,
            &[
                "定位销",
                "圆柱销",
                "圆锥销",
                "弹性销",
                "开口销",
                "销轴",
                "销钉",
            ],
        ),
        (Washer, &["垫圈", "平垫", "弹垫", "弹簧垫片"]),
        (Nut, &["螺母", "螺帽"]),
        (
            Spacer,
            &[
                "隔套",
                "隔柱",
                "垫柱",
                "隔圈",
                "间隔套",
                "间隔柱",
                "间隔环",
                "隔离柱",
            ],
        ),
    ];
    let assembly = text.contains("组合") && (text.contains("螺钉") || text.contains("螺丝"));
    for &(kind, names) in NAMES {
        if names.iter().any(|name| text.contains(name)) {
            let role = match (assembly, kind) {
                (true, Screw | Washer) => ScrewAssembly,
                _ => kind,
            };
            found = found.merge(Evidence::One(role));
        }
    }
    for token in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        let kind = match token {
            "screw" | "screws" => Screw,
            "bolt" | "bolts" => Bolt,
            "stud" | "studs" => Stud,
            "pin" | "pins" => Pin,
            "washer" | "washers" => Washer,
            "nut" | "nuts" => Nut,
            "spacer" | "spacers" => Spacer,
            "hole" | "holes" | "seat" | "mount" | "holder" | "driver" | "kit" | "assy"
            | "assembly" | "for" | "with" | "use" | "uses" | "install" | "without" | "note"
            | "not" | "plate" | "bracket" | "ball" | "lead" | "connector" | "slot" | "cover"
            | "material" => return Evidence::Missing,
            _ => continue,
        };
        found = found.merge(Evidence::One(kind));
    }
    if text
        .split(|c: char| !c.is_alphabetic())
        .any(|word| word == "销")
    {
        found = found.merge(Evidence::One(Pin));
    }
    if (!assembly && text.contains("组合"))
        || [
            "孔",
            "座",
            "螺丝刀",
            "螺丝批",
            "组件",
            "套装",
            "总成",
            "支架",
            "安装",
            "适用",
            "配用",
            "配套",
            "配合",
            "使用",
            "备注",
            "不含",
            "用于",
            "另配",
            "搭配",
            "固定板",
        ]
        .iter()
        .any(|word| text.contains(word))
    {
        return Evidence::Missing;
    }
    found
}

#[derive(Debug, PartialEq, Eq)]
pub struct ProductEvidence {
    pub role: Evidence,
    /// 解码后的名称或独立规格线索，不含 PRODUCT.name。最多 8 条，跳过超过 256 字节的原文。
    pub labels: Vec<String>,
    /// 名称证据不完整时不能据已保留的部分确定规格。
    pub incomplete: bool,
}

impl ProductEvidence {
    const EMPTY: Self = Self {
        role: Evidence::Missing,
        labels: Vec::new(),
        incomplete: false,
    };

    fn from_text(text: String) -> Self {
        let role = evidence(&text);
        let mut labels = Vec::new();
        let relevant =
            (matches!(role, Evidence::One(_)) || metric_hint(&text)) && !unrelated_label(&text);
        let incomplete = relevant && text.len() > 256;
        if relevant && !incomplete {
            labels.push(text);
        }
        Self {
            role,
            labels,
            incomplete,
        }
    }

    fn merge(&mut self, other: &Self) {
        // 共享的表示可能被多次引用，只限制原文复制，不截断角色冲突判断。
        self.role = self.role.merge(other.role);
        self.incomplete |= other.incomplete;
        for label in &other.labels {
            if self.labels.contains(label) {
                continue;
            }
            if self.labels.len() == 8 {
                self.incomplete = true;
                break;
            }
            self.labels.push(label.clone());
        }
    }
}

fn metric_hint(text: &str) -> bool {
    let Some(rest) = text.trim().strip_prefix(['M', 'm']) else {
        return false;
    };
    rest.starts_with(|c: char| c.is_ascii_digit())
        && rest
            .strip_suffix("mm")
            .unwrap_or(rest)
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ' ' | 'x' | 'X' | '×' | '*'))
}

type Id = u64;

#[derive(Default)]
struct Index {
    products: HashMap<Id, (String, ProductEvidence)>,
    formations: HashMap<Id, Id>,
    definitions: HashMap<Id, Id>,
    properties: HashMap<Id, Id>,
    links: Vec<(Id, Id)>,
    representations: HashMap<Id, Vec<Id>>,
    items: HashMap<Id, ProductEvidence>,
}

pub fn product_roles(path: &Path) -> io::Result<HashMap<String, Evidence>> {
    Ok(product_evidence(path)?
        .into_iter()
        .filter(|(_, e)| e.role != Evidence::Missing)
        .map(|(name, e)| (name, e.role))
        .collect())
}

/// 键为唯一的 PRODUCT.name（空时用 id），值仅来自产品描述和对应的名称类属性。
pub fn product_evidence(path: &Path) -> io::Result<HashMap<String, ProductEvidence>> {
    let mut file = File::open(path)?;
    let mut index = Index::default();
    let mut seen = HashSet::new();
    let mut buf = [0; 32 * 1024];
    let mut record = Vec::new();
    let mut oversized = false;
    let mut quoted = false;
    let mut comment = false;
    let mut prev = 0;
    loop {
        let len = file.read(&mut buf)?;
        if len == 0 {
            break;
        }
        for &byte in &buf[..len] {
            if comment {
                if prev == b'*' && byte == b'/' {
                    comment = false;
                    prev = 0;
                } else {
                    prev = byte;
                }
                continue;
            }
            if !quoted && prev == b'/' && byte == b'*' {
                comment = true;
                record.pop();
                prev = 0;
                continue;
            }
            prev = byte;
            // 连续两个单引号切换两次，分号仍在字符串内。
            if byte == b'\'' {
                quoted = !quoted;
            } else if !quoted && byte == b';' {
                if let Ok(line) = std::str::from_utf8(&record) {
                    if oversized {
                        if line.starts_with('#') && line.contains("=PRODUCT(") {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "STEP 产品记录过长",
                            ));
                        }
                    } else if let Some(id) = index.insert(line)
                        && !seen.insert(id)
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "STEP 实体编号重复",
                        ));
                    }
                }
                record.clear();
                oversized = false;
                continue;
            } else if !quoted && byte.is_ascii_whitespace() {
                continue;
            }
            // 大型几何列表可能跨越多个缓冲区，不保留截断的实体。
            if record.len() == 1024 * 1024 {
                oversized = true;
            } else if !oversized {
                record.push(byte);
            }
        }
    }
    Ok(index.finish())
}

fn reference(field: &str) -> Option<Id> {
    field.strip_prefix('#')?.parse().ok()
}

// 参数列表中只在最外层切分，不递归解析聚合或构造类型。
fn fields(mut args: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let mut quoted = false;
        let mut depth = 0usize;
        for (i, byte) in args.bytes().enumerate() {
            match byte {
                b'\'' => quoted = !quoted,
                _ if quoted => (),
                b'(' => depth += 1,
                b')' => depth = depth.checked_sub(1)?,
                b',' if depth == 0 => {
                    let value = &args[..i];
                    args = &args[i + 1..];
                    return Some(value);
                }
                _ => (),
            }
        }
        (!quoted && depth == 0 && !args.is_empty()).then(|| std::mem::take(&mut args))
    })
}

fn string(field: &str) -> Option<String> {
    let mut raw = field.strip_prefix('\'')?.strip_suffix('\'')?;
    let mut result = String::new();
    while let Some(i) = raw.find(['\'', '\\']) {
        result.push_str(&raw[..i]);
        raw = &raw[i..];
        if let Some(rest) = raw.strip_prefix("''") {
            result.push('\'');
            raw = rest;
        } else if let Some(rest) = raw.strip_prefix(r"\\") {
            result.push('\\');
            raw = rest;
        } else {
            let rest = raw.strip_prefix(r"\X2\")?;
            let (hex, rest) = rest.split_once(r"\X0\")?;
            if !hex.len().is_multiple_of(4) || !hex.is_ascii() {
                return None;
            }
            let units = (0..hex.len())
                .step_by(4)
                .map(|pos| u16::from_str_radix(&hex[pos..pos + 4], 16).ok())
                .collect::<Option<Vec<_>>>()?;
            result.push_str(&String::from_utf16(&units).ok()?);
            raw = rest;
        }
    }
    result.push_str(raw);
    Some(result)
}

fn unrelated(field: &str) -> bool {
    string(field).is_none_or(|label| unrelated_label(&label))
}

fn unrelated_label(label: &str) -> bool {
    let label = label.to_ascii_lowercase();
    [
        "material", "remark", "note", "comment", "材料", "材质", "备注", "注释",
    ]
    .iter()
    .any(|word| label.contains(word))
}

fn name_field(field: &str) -> bool {
    let Some(label) = string(field) else {
        return false;
    };
    matches!(
        label.trim().to_ascii_lowercase().as_str(),
        "name"
            | "cname"
            | "part name"
            | "part_name"
            | "partname"
            | "product name"
            | "description"
            | "part description"
            | "designation"
            | "title"
            | "名称"
            | "品名"
            | "零件名称"
            | "零件名"
            | "产品名称"
            | "物料名称"
            | "物料描述"
            | "描述"
            | "中文名称"
    )
}

impl Index {
    fn insert(&mut self, line: &str) -> Option<Id> {
        let (id, rhs) = line.split_once('=')?;
        let (kind, args) = rhs.strip_suffix(')')?.split_once('(')?;
        let mut args = fields(args);
        match kind {
            "PRODUCT" => {
                let code = args.next()?;
                let name = string(args.next()?)?;
                let name = if name.trim().is_empty() {
                    string(code)?
                } else {
                    name
                };
                if !name.trim().is_empty() {
                    let desc = string(args.next()?)
                        .map_or(ProductEvidence::EMPTY, ProductEvidence::from_text);
                    self.products.insert(reference(id)?, (name, desc));
                }
            }
            "PRODUCT_DEFINITION_FORMATION"
            | "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE" => {
                self.formations
                    .insert(reference(id)?, reference(args.nth(2)?)?);
            }
            "PRODUCT_DEFINITION" => {
                self.definitions
                    .insert(reference(id)?, reference(args.nth(2)?)?);
            }
            "PROPERTY_DEFINITION" => {
                if !unrelated(args.next()?) {
                    self.properties
                        .insert(reference(id)?, reference(args.nth(1)?)?);
                }
            }
            "PROPERTY_DEFINITION_REPRESENTATION" => {
                self.links
                    .push((reference(args.next()?)?, reference(args.next()?)?));
            }
            "REPRESENTATION" => {
                if !unrelated(args.next()?) {
                    let list = args.next()?.strip_prefix('(')?.strip_suffix(')')?;
                    let items = list.split(',').filter_map(reference).collect();
                    self.representations.insert(reference(id)?, items);
                }
            }
            "DESCRIPTIVE_REPRESENTATION_ITEM" => {
                if name_field(args.next()?) {
                    let value = string(args.next()?)?;
                    self.items
                        .insert(reference(id)?, ProductEvidence::from_text(value));
                }
            }
            _ => return None,
        }
        reference(id)
    }

    fn finish(mut self) -> HashMap<String, ProductEvidence> {
        let mut summaries = HashMap::new();
        for (property, representation) in self.links {
            let Some((_, desc)) = self
                .properties
                .get(&property)
                .and_then(|id| self.definitions.get(id))
                .and_then(|id| self.formations.get(id))
                .and_then(|id| self.products.get_mut(id))
            else {
                continue;
            };
            let summary = summaries.entry(representation).or_insert_with(|| {
                let mut summary = ProductEvidence::EMPTY;
                if let Some(items) = self.representations.get(&representation) {
                    for item in items.iter().filter_map(|id| self.items.get(id)) {
                        summary.merge(item);
                    }
                }
                summary
            });
            desc.merge(summary);
        }
        // 同名的无属性产品也会使映射失去唯一性。
        let mut unique = HashMap::new();
        for (name, desc) in self.products.into_values() {
            unique
                .entry(name)
                .and_modify(|e| *e = ProductEvidence::EMPTY)
                .or_insert(desc);
        }
        unique.retain(|_, e| e.role != Evidence::Missing || !e.labels.is_empty() || e.incomplete);
        unique
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_roles_from_features_and_kits() {
        use Role::*;
        for (label, expected) in [
            ("内六角圆柱头螺钉 M4×12", Screw),
            ("组合螺钉", ScrewAssembly),
            ("螺钉和弹垫组合件", ScrewAssembly),
            ("HEX_BOLT-M6", Bolt),
            ("双头螺柱", Stud),
            ("dowel pin", Pin),
            ("弹簧垫圈", Washer),
            ("六角螺母", Nut),
            ("spacer", Spacer),
        ] {
            assert_eq!(role(label), Some(expected), "{label}");
        }
        for label in [
            "M4",
            "spindle",
            "screw hole",
            "螺钉孔",
            "bolt + nut",
            "螺钉与螺母组合件",
            "螺丝刀",
            "支架配用螺栓",
            "平垫/螺母",
            "plate for pin",
        ] {
            assert_eq!(role(label), None, "{label}");
        }
    }

    fn step(data: &str) -> io::Result<tempfile::NamedTempFile> {
        let file = tempfile::NamedTempFile::new()?;
        std::fs::write(file.path(), data)?;
        Ok(file)
    }

    fn extract(data: &str) -> io::Result<HashMap<String, Evidence>> {
        product_roles(step(data)?.path())
    }

    use Evidence::{Conflict, One};

    #[test]
    fn joins_forward_references_and_decodes_only_name_properties() -> io::Result<()> {
        let file = step(
            r"ISO-10303-21; DATA;
            /* ; #11=PRODUCT('','fake','nut',()); */
            #1 = PROPERTY_DEFINITION_REPRESENTATION(#2, #3);
            #11 = PROPERTY_DEFINITION_REPRESENTATION(#2, #3);
            #3 = REPRESENTATION('', (#4, #5, #6, #4, #12), #91);
            #4 = DESCRIPTIVE_REPRESENTATION_ITEM('\X2\54C1540D\X0\',
                '\X2\87BA9489\X0\ M4×12');
            #12 = DESCRIPTIVE_REPRESENTATION_ITEM('CNAME','M4×12');
            #5 = DESCRIPTIVE_REPRESENTATION_ITEM('Material','washer');
            #6 = DESCRIPTIVE_REPRESENTATION_ITEM('备注','Pin');
            #2 = PROPERTY_DEFINITION('Properties', '', #7);
            #7 = PRODUCT_DEFINITION('', '', /* ; */ #8, #92);
            #8 = PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE('', '', #9, .MADE.);
            #9 = PRODUCT('other','A''B; C,/*x*/','not specified',(#93));
            #10 = PRODUCT('fallback','','hex nut',(#93));
            #13 = PRODUCT('','size','M5x8mm',(#93));
            #14 = PRODUCT('','ambiguous','M5x8mm',(#93));
            #15 = PRODUCT('','ambiguous','',(#93));
            ENDSEC; END-ISO-10303-21;",
        )?;
        let products = product_evidence(file.path())?;
        assert_eq!(products.len(), 3);
        assert_eq!(products["A'B; C,/*x*/"].labels, ["螺钉 M4×12", "M4×12"]);
        assert_eq!(products["fallback"].labels, ["hex nut"]);
        assert_eq!(products["size"].role, Evidence::Missing);
        assert_eq!(products["size"].labels, ["M5x8mm"]);
        assert_eq!(
            product_roles(file.path())?,
            HashMap::from([
                ("A'B; C,/*x*/".into(), One(Role::Screw)),
                ("fallback".into(), One(Role::Nut)),
            ])
        );
        Ok(())
    }

    #[test]
    fn cname_survives_placeholder_descriptions_and_is_independent_of_product_name() -> io::Result<()>
    {
        let data = r"#1=PRODUCT('','bolt','not available',());
            #2=PRODUCT_DEFINITION_FORMATION('','',#1);
            #3=PRODUCT_DEFINITION('','',#2,#0);
            #4=PROPERTY_DEFINITION('Properties','',#3);
            #5=PROPERTY_DEFINITION_REPRESENTATION(#4,#6);
            #6=REPRESENTATION('',(#7),#0);
            #7=DESCRIPTIVE_REPRESENTATION_ITEM('CNAME','\X2\87BA9489\X0\');";
        assert_eq!(extract(data)?.get("bolt"), Some(&One(Role::Screw)));
        assert_eq!(
            extract(&data.replace("not available", "pin hole"))?.get("bolt"),
            Some(&One(Role::Screw))
        );
        assert_eq!(
            extract(&data.replace("not available", "pin"))?.get("bolt"),
            Some(&Conflict { shaft_hint: true })
        );
        let accessory = data.replace("Properties", "配件").replace("CNAME", "");
        assert!(extract(&accessory)?.is_empty());
        Ok(())
    }

    #[test]
    fn skips_large_geometry_and_rejects_duplicate_product_ids() -> io::Result<()> {
        let data = format!(
            "#1=POLYLINE('',({}));#2=PRODUCT('','P','pin',());",
            "#3,".repeat(360_000)
        );
        assert_eq!(extract(&data)?.get("P"), Some(&One(Role::Pin)));
        let file = step(&format!(
            "#1=PRODUCT('','P','pin {}',());",
            "a".repeat(1024)
        ))?;
        let products = product_evidence(file.path())?;
        assert_eq!(products["P"].role, One(Role::Pin));
        assert!(products["P"].labels.is_empty());
        assert!(products["P"].incomplete);
        let mut names = ProductEvidence::EMPTY;
        for i in 0..9 {
            names.merge(&ProductEvidence::from_text(format!("螺钉 M5×{}", i + 6)));
        }
        assert_eq!(names.labels.len(), 8);
        assert!(names.incomplete);
        let repeated = extract("#1=PRODUCT('','A','pin',());#1=PRODUCT('','B','bolt',());");
        assert!(matches!(repeated, Err(e) if e.kind() == io::ErrorKind::InvalidData));
        Ok(())
    }

    #[test]
    fn rejects_ambiguous_names_conflicts_and_unlinked_items() -> io::Result<()> {
        let result = extract(
            r"#1=PRODUCT('','A','bolt',()); #2=PRODUCT('','A','',());
            #3=PRODUCT('','B','stud',()); #4=PRODUCT('','C','',());
            #5=PRODUCT_DEFINITION_FORMATION('','',#3);
            #6=PRODUCT_DEFINITION('','',#5,#0);
            #7=PROPERTY_DEFINITION('Description','',#6);
            #8=PROPERTY_DEFINITION_REPRESENTATION(#7,#9);
            #9=REPRESENTATION('',(#10),#0);
            #10=DESCRIPTIVE_REPRESENTATION_ITEM('description','bolt');
            #11=DESCRIPTIVE_REPRESENTATION_ITEM('Description','pin');
            #16=PRODUCT_DEFINITION_FORMATION('','',#4);
            #17=PRODUCT_DEFINITION('','',#16,#0);
            #18=PROPERTY_DEFINITION('Material','',#17);
            #19=PROPERTY_DEFINITION_REPRESENTATION(#18,#9);
            #12=PRODUCT('','G','screw + nut',());
            #13=PRODUCT('','D','\X2\D800\X0\nut',());
            #14=PRODUCT('','E','',()); #15=PRODUCT('','F','支架配用螺栓',());
            #999999999999999999999999=PRODUCT('','overflow','pin',());",
        )?;
        assert_eq!(
            result,
            HashMap::from([
                ("B".into(), Conflict { shaft_hint: true }),
                ("G".into(), Conflict { shaft_hint: true })
            ])
        );
        Ok(())
    }
}
