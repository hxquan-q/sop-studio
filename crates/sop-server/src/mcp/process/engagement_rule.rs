pub(super) struct Rule {
    pub operator: &'static str,
    pub multiple: f64,
}

pub(super) fn parse_rule(text: &str) -> Option<Rule> {
    let mut rule = None;
    // 逗号后的内容可能仍在限定同一个长度，不能截断。
    for clause in text.split(['；', ';', '。', '\r', '\n']) {
        if clause.contains("旋合") {
            if rule.is_some() {
                return None;
            }
            rule = Some(parse_clause(clause.trim())?);
        } else if clause.contains(['>', '<', '≥', '≤', 'd', 'D'])
            || clause.to_ascii_lowercase().contains("mm")
            || clause.contains("毫米")
            || [
                "公称直径",
                "大于",
                "小于",
                "不得",
                "不少于",
                "不超过",
                "上限",
                "下限",
                "超过",
                "低于",
                "至少",
                "至多",
                "建议",
                "推荐",
                "仅供参考",
            ]
            .iter()
            .any(|&word| clause.contains(word))
        {
            return None;
        }
    }
    rule
}

fn parse_clause(clause: &str) -> Option<Rule> {
    let (subject, rest) = clause.split_once("旋合")?;
    // 并列的力矩条款可能以逗号而非分号结束，不能把力矩下限读作旋合下限。
    let subject = match subject.rsplit_once(['，', ',']) {
        Some((prefix, tail))
            if prefix.contains("力矩")
                && prefix.trim_end().ends_with("kgf.cm")
                && !prefix.contains("建议")
                && !prefix.contains("推荐") =>
        {
            tail.trim()
        }
        _ => subject.trim_end(),
    };
    let subject = subject.strip_suffix("有效").unwrap_or(subject).trim_end();
    if !matches!(subject, "" | "螺钉" | "螺纹" | "螺栓") {
        return None;
    }

    let rest = rest.trim_start();
    let rest = rest.strip_prefix("长度").unwrap_or(rest).trim_start();
    let rest = ["必须", "要求", "应", "须", "需"]
        .into_iter()
        .find_map(|word| rest.strip_prefix(word))
        .unwrap_or(rest)
        .trim_start();
    let (operator, value) = [
        ("大于等于", ">="),
        ("不小于", ">="),
        (">=", ">="),
        ("≥", ">="),
        ("大于", ">"),
        (">", ">"),
    ]
    .into_iter()
    .find_map(|(word, op)| rest.strip_prefix(word).map(|value| (op, value)))?;
    let number = value
        .strip_suffix(['d', 'D'])
        .or_else(|| value.strip_suffix("倍公称直径"))?
        .trim();
    if !number
        .split('.')
        .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let multiple = number.parse::<f64>().ok()?;
    (multiple.is_finite() && multiple > 0.0).then_some(Rule { operator, multiple })
}

#[cfg(test)]
mod tests {
    use super::parse_rule;

    #[test]
    fn reads_only_the_engagement_lower_bound() {
        for (text, op, multiple) in [
            ("扭矩要求12kgf.cm；螺钉旋合大于2d；先定位", ">", 2.0),
            (
                "校准电批力矩，M5要求不小于11kgf.cm，旋合长度大于2d；检查",
                ">",
                2.0,
            ),
            ("有效旋合长度 ≥ 1.5 D", ">=", 1.5),
            ("螺纹旋合长度不小于2倍公称直径", ">=", 2.0),
            ("旋合长度应大于等于1D", ">=", 1.0),
        ] {
            assert_eq!(
                parse_rule(text).map(|r| (r.operator, r.multiple)),
                Some((op, multiple)),
                "{text}"
            );
        }
    }

    #[test]
    fn rejects_ambiguous_or_nonbinding_clauses() {
        for text in [
            "旋合长度≥1d；且不得少于8mm",
            "旋合长度大于2d；旋合长度大于3d",
            "旋合长度大于2d，且不超过3d",
            "旋合长度大于2d；小于3d",
            "旋合长度大于2~3d",
            "不要求旋合长度大于2d",
            "旋合长度建议大于2d",
            "旋合长度大于2dm",
            "旋合长度大于2d+1mm",
            "旋合长度大于0d",
            "旋合长度按图；锁紧力矩大于2d",
        ] {
            assert!(parse_rule(text).is_none(), "{text}");
        }
    }
}
