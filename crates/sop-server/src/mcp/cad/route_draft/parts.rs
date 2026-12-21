use super::*;

// 以实际实例对合并多处截面，同一件不会因多个圆柱段重复投料。
pub(in crate::mcp::cad) fn actions(
    c: &graph::Checked,
    steps: &mut [Value],
) -> ApiResult<Vec<Value>> {
    let mut pairs = BTreeMap::<(&str, &str), Vec<&Value>>::new();
    for r in list(&c.graph["parts"]) {
        let (a, b) = (path(&r["a"])?, path(&r["b"])?);
        pairs.entry((a.min(b), a.max(b))).or_default().push(r);
    }
    let mut rows = Vec::new();
    for (index, ((a, b), sections)) in pairs.into_iter().enumerate() {
        let id = format!("P{}", index + 1);
        let mut between = BTreeSet::new();
        let mut nested = BTreeSet::new();
        let mut contacts = 0;
        let mut partial = false;
        for s in &sections {
            if s["relation"] == "localFaceContact" {
                contacts += 1;
            } else {
                nested.insert(path(&s["a"])?);
                between.extend(list(&s["intermediate"]).filter_map(Value::as_str));
                partial |= s["partial"] == true;
            }
        }
        let (action, instruction, check) = if !between.is_empty() {
            (
                "checkLayers",
                format!("核对 {a} 与 {b} 之间的嵌套层次"),
                "已命中中间件，不按直接配合编排；逐截面核对内外件",
            )
        } else if nested.is_empty() {
            (
                "alignFaces",
                format!("对齐 {a} 与 {b} 的孔口，核对两侧端面贴合"),
                "仅孔口四向采样点贴合，核对定位基准及支承范围",
            )
        } else if nested.len() == 1 && !partial {
            let (inner, outer) = if nested.contains(a) { (a, b) } else { (b, a) };
            (
                "alignBore",
                format!("将 {inner} 的外圆与 {outer} 的孔同轴对正，核对插装条件"),
                "核实插入端、路径、限位与公差；不据半径差判断压装",
            )
        } else {
            (
                "checkNesting",
                format!("核对 {a} 与 {b} 的同轴嵌套位置"),
                "径向检查不完整或内外关系不唯一，复核夹层与装入路径",
            )
        };
        let bom = |p: &str| {
            let s = sections[0];
            if s["a"] == p {
                &s["aBomRows"]
            } else {
                &s["bBomRows"]
            }
        };
        let mut item = json!({"kind":"partAction","interfaceId":id,"a":a,"b":b,"aBomRows":bom(a),"bBomRows":bom(b),"action":action,"instruction":instruction,"check":check,"sections":sections.len(),"contactSections":contacts,"intermediate":between,"partial":partial,"order":"undetermined","hold":true});
        for (side, p) in [("aRegistration", a), ("bRegistration", b)] {
            let mut field = json!({});
            mapping(&c.route, p, None, None).fields(&c.route, &mut field);
            item[side] = field;
        }
        for step in steps
            .iter_mut()
            .filter(|s| s["action"] == "install" && (s["occurrence"] == a || s["occurrence"] == b))
        {
            if step["interfaces"].is_null() {
                step["interfaces"] = json!([]);
            }
            if let Some(ids) = step["interfaces"].as_array_mut() {
                ids.push(json!(id));
            }
        }
        rows.push(item);
        for s in sections {
            let mut section = s.clone();
            section["interfaceId"] = json!(id);
            rows.push(section);
        }
    }
    Ok(rows)
}
