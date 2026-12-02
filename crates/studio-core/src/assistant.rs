pub enum Request {
    Reflow,
    Parameters,
    SelfCheck,
    MutualCheck,
    Steps,
    Review,
    Unsupported,
}

pub fn intent(prompt: &str) -> Request {
    let has = |terms: &[&str]| terms.iter().any(|term| prompt.contains(term));
    if has(&[
        "改扭矩",
        "改力矩",
        "改参数",
        "修改参数",
        "改成",
        "修改扭矩",
        "签核",
        "放行",
    ]) {
        return Request::Unsupported;
    }
    if has(&["标注", "引线"]) && has(&["重排", "重新排", "整理", "优化", "排一下"])
    {
        return Request::Reflow;
    }
    if has(&["核对", "审查", "检查项"]) || (has(&["互检"]) && has(&["自检"])) {
        return Request::Review;
    }
    if has(&["互检"]) {
        return Request::MutualCheck;
    }
    if has(&["自检"]) {
        return Request::SelfCheck;
    }
    if has(&[
        "参数", "扭矩", "力矩", "温度", "时间", "多少", "数值", "公斤", "预热", "分钟",
    ]) {
        return Request::Parameters;
    }
    if has(&["步骤", "怎么做", "工序内容", "作业内容", "安装", "装配"]) {
        return Request::Steps;
    }
    Request::Unsupported
}

pub fn section(label: &str, lines: &[String]) -> String {
    let lines = if lines.is_empty() {
        "受控页面未单列这一项。".into()
    } else {
        lines.join("\n")
    };
    format!("{label}\n{lines}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_turn_parameter_or_release_requests_into_proposals() {
        assert!(matches!(
            intent("重排标注，把扭矩改成 28"),
            Request::Unsupported
        ));
        assert!(matches!(intent("替我签核再重排标注"), Request::Unsupported));
        assert!(matches!(intent("重排当前工序标注"), Request::Reflow));
        assert!(matches!(
            intent("A05 螺钉的扭矩是多少？"),
            Request::Parameters
        ));
    }
}
