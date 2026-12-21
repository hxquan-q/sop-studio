//! 只比较名称明确写出的标称规格，不把 STEP 底孔、光杆或数量当成螺纹规格。
use super::*;
use serde::Serialize;
use sop_ingest::fastener::{Role, role};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Head {
    Pan,
    Cylindrical,
    Countersunk,
    Hex,
    Round,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Spec {
    pub role: Role,
    pub diameter_mm: f64,
    pub length_mm: Option<f64>,
    pitch_mm: Option<f64>,
    head: Option<Head>,
}

pub(super) fn bom_role(line: &BomLine) -> Option<Role> {
    let named = role(&line.name)?;
    let described = line.specification.as_deref().and_then(role);
    match (named, described) {
        (Role::Screw, Some(Role::ScrewAssembly)) => Some(Role::ScrewAssembly),
        _ => Some(named),
    }
}

pub(super) fn role_conflict(line: &BomLine, kind: Role) -> bool {
    line.specification
        .as_deref()
        .and_then(role)
        .is_some_and(|r| r != kind && !(kind == Role::ScrewAssembly && r == Role::Screw))
}

pub(super) fn has_head(text: &str) -> bool {
    !matches!(head(text), Ok(None))
}

fn head(text: &str) -> Result<Option<Head>, ()> {
    let mut found = None;
    for (token, kind) in [
        ("盘头", Head::Pan),
        ("柱头", Head::Cylindrical),
        ("沉头", Head::Countersunk),
        ("埋头", Head::Countersunk),
        ("六角头", Head::Hex),
        ("圆头", Head::Round),
    ] {
        if text.contains(token) && found.replace(kind).is_some_and(|h| h != kind) {
            return Err(());
        }
    }
    Ok(found)
}

// 区别于头下实长：沉头、组合件的标称长度参与同规格比较，但不扣夹持厚度。
fn size(text: &str, kind: Role) -> Result<Option<Spec>, ()> {
    if !joint::has_metric(text) {
        return Ok(None);
    }
    let (diameter, tail) = joint::bom_metric(text).ok_or(())?;
    let mut spec = Spec {
        role: kind,
        diameter_mm: diameter,
        length_mm: None,
        pitch_mm: None,
        head: head(text)?,
    };
    if let Some(rest) = tail.strip_prefix(['x', 'X', '×', '*']) {
        let rest = rest.trim_start();
        let n = rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(rest.len());
        let value = rest[..n].parse::<f64>().map_err(|_| ())?;
        let extra = rest[n..].trim_start();
        let extra = extra.strip_prefix("mm").unwrap_or(extra).trim_start();
        if !value.is_finite()
            || value <= 0.
            || extra
                .starts_with(|c: char| c.is_ascii_alphanumeric() || "/×*~～±+-、或至".contains(c))
            || extra.contains(['×', '*', '或', '±', '~', '～'])
        {
            return Err(());
        }
        match kind {
            Role::Nut if value < diameter => spec.pitch_mm = Some(value),
            Role::Screw | Role::ScrewAssembly | Role::Bolt | Role::Stud
                if value >= diameter && !text.contains("螺距") =>
            {
                spec.length_mm = Some(value)
            }
            _ => return Err(()),
        }
    }
    Ok(Some(spec))
}

impl Spec {
    fn merge(self, other: Self) -> Option<Self> {
        if self.role != other.role || self.diameter_mm != other.diameter_mm {
            return None;
        }
        fn agree<T: Copy + PartialEq>(a: Option<T>, b: Option<T>) -> Option<Option<T>> {
            match (a, b) {
                (Some(x), Some(y)) if x != y => None,
                _ => Some(a.or(b)),
            }
        }
        Some(Self {
            head: agree(self.head, other.head)?,
            length_mm: agree(self.length_mm, other.length_mm)?,
            pitch_mm: agree(self.pitch_mm, other.pitch_mm)?,
            ..self
        })
    }

    pub fn bom(line: &BomLine) -> Option<Self> {
        let kind = bom_role(line)?;
        let text = line.specification.as_deref().unwrap_or_default();
        if role_conflict(line, kind) {
            return None;
        }
        Self::labels(kind, [line.name.as_str(), text])
            .ok()
            .flatten()
    }

    pub fn labels<'a>(
        kind: Role,
        labels: impl IntoIterator<Item = &'a str>,
    ) -> Result<Option<Self>, ()> {
        let mut result: Option<Self> = None;
        let mut shape = None;
        for text in labels {
            if let Some(h) = head(text)?
                && shape.replace(h).is_some_and(|v| h != v)
            {
                return Err(());
            }
            if let Some(spec) = size(text, kind)? {
                result = Some(match result {
                    None => spec,
                    Some(old) => old.merge(spec).ok_or(())?,
                });
            }
        }
        if let Some(s) = &mut result {
            s.head = shape;
        }
        Ok(result)
    }

    pub fn matches(self, other: Self) -> bool {
        if self.merge(other).is_none() {
            return false;
        }
        match self.role {
            Role::Screw | Role::Bolt | Role::ScrewAssembly | Role::Stud => {
                self.length_mm.is_some()
                    && self.length_mm == other.length_mm
                    && self.head == other.head
            }
            Role::Nut => self.pitch_mm == other.pitch_mm,
            _ => false,
        }
    }

    pub fn comparable_length(self) -> Option<f64> {
        if matches!(self.role, Role::Screw | Role::Bolt)
            && self.head.is_some_and(|h| h != Head::Countersunk)
        {
            self.length_mm
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compares_only_compatible_sizes_and_head_conventions() -> Result<(), &'static str> {
        let read = |kind, text| Spec::labels(kind, [text]).ok().flatten();
        let screw = |s| read(Role::Screw, s);
        let a = screw("盘头螺钉 M3×10").ok_or("盘头规格")?;
        assert!(screw("M3*10 盘头螺钉").is_some_and(|b| a.matches(b)));
        assert!(!screw("沉头 M3x10").is_some_and(|b| a.matches(b)));
        assert!(!screw("盘头 M3x12").is_some_and(|b| a.matches(b)));
        assert!(screw("M3×0.5").is_none());
        assert!(screw("M3x8/10").is_none());
        assert!(Spec::labels(Role::Screw, ["M3×8", "M3×10"]).is_err());
        assert_eq!(
            read(Role::Nut, "M6×0.75 螺母").and_then(|v| v.pitch_mm),
            Some(0.75)
        );
        assert_eq!(screw("沉头 M3×10").and_then(Spec::comparable_length), None);
        Ok(())
    }
}
