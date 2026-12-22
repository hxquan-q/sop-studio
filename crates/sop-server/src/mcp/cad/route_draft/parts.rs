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
    index_sites(&mut rows)?;
    Ok(rows)
}

// 同孔多段共用一次试移；不同实例对即使同孔，也不能共享移动件集合。
fn index_sites(rows: &mut [Value]) -> ApiResult<()> {
    #[derive(Default)]
    struct Site<'a> {
        members: BTreeSet<&'a str>,
        indices: Vec<usize>,
        nested: bool,
        partial: bool,
    }
    let mut sites = BTreeMap::new();
    for (i, r) in rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r["kind"] == "partInterface")
    {
        let hole = r["site"]
            .as_u64()
            .ok_or_else(|| ApiError::internal("截面缺少孔位"))?;
        let site = sites
            .entry((hole, path(&r["interfaceId"])?))
            .or_insert_with(Site::default);
        site.indices.push(i);
        site.nested |= r["relation"] == "coaxialNesting";
        site.partial |= r["partial"] == true;
        for member in [&r["a"], &r["b"]]
            .into_iter()
            .chain(list(&r["intermediate"]))
        {
            site.members.insert(path(member)?);
        }
    }
    let mut ranked: Vec<_> = sites.into_values().collect();
    ranked.sort_by_key(|s| {
        (
            s.members.len() <= 2,
            !s.nested,
            std::cmp::Reverse(s.indices.len()),
            s.members.len(),
            !s.partial,
        )
    });
    let mut index = 0;
    let mut marks = Vec::new();
    for site in ranked {
        let n = site.members.len();
        let rank = if n > motion::MAX_PARTS {
            None
        } else {
            index += 1;
            Some(index - 1)
        };
        marks.push((site.indices, rank, n));
    }
    for (indices, rank, n) in marks {
        for i in indices {
            rows[i]["queueIndex"] = json!(rank);
            rows[i]["participantCount"] = json!(n);
        }
    }
    Ok(())
}

pub(in crate::mcp::cad) fn queue_len(rows: &[Value]) -> usize {
    rows.iter()
        .filter_map(|r| r["queueIndex"].as_u64())
        .max()
        .map_or(0, |i| i as usize + 1)
}
