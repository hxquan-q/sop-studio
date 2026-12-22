use super::*;
use sop_model::SourceKind;

fn label(v: &Value) -> Value {
    let Some(key) = v.as_str() else {
        return Value::Null;
    };
    json!(match key {
        "registered" => "按直接分料登记",
        "nameCandidate" => "名称相同，待核",
        "proposed" => "未归属",
        "conflict" => "冲突待核",
        "unverified" => "登记来源待核",
        "materialReview" => "物料待核",
        "candidate" => "规格候选",
        "reliable" => "可靠匹配",
        "contested" => "争用",
        "unresolved" => "依据不足",
        "initial" => "初紧",
        "final" => "终紧",
        "retighten" => "复紧",
        "inOrder" => "登记顺序相符",
        "sameOperation" => "同工序内核对",
        "inverted" => "顺序倒置",
        "noAxisHit" => "轴线未命中",
        "unchecked" => "未核实",
        "obstructionObserved" => "发现遮挡",
        "shaft" => "紧固位置",
        "accessory" => "随组附件",
        "deferred" => "组内待核",
        "unlocated" => "未定位",
        "nameSuffix" => "仅共同尾词",
        "targetName" => "名称相同",
        "diameterContrast" => "仅孔径差",
        "undetermined" => "对象未定",
        "ambiguousGeometry" => "几何不唯一",
        "singleHost" => "单一宿主",
        "accessoryOnly" => "附件无唯一杆件",
        "localFaceContact" => "孔口局部贴合",
        "coaxialNesting" => "同轴嵌套",
        "intermediateObserved" => "已见中间件",
        "noIntermediateHit" => "四向未见中间件",
        "nominalCoincidence" => "半径差在分辨率内",
        "incomplete" => "未核实完整间隔",
        "diameterConflict" => "孔径冲突待核",
        "unverifiedDirection" => "部分方向未核实",
        "multipleShafts" => "存在多根杆件",
        "coincidentPoints" => "投影位置重合",
        "noUniqueShaft" => "无唯一杆件",
        "splitOrderUnverified" => "拆批后顺序未核实",
        "crossOrderUnverified" => "交叉顺序未核实",
        "centerOrderUnverified" => "中心向外顺序未核实",
        "axisOnly" => "已查杆头轴线",
        "notEligible" => "未查，杆头方向未确认",
        "base" => "基准件",
        "place" => "装入",
        "placeAssembly" => "子装配整体装入",
        "fasten" => "紧固",
        "fitAccessory" => "装附件",
        "prefit" => "先装到零件上再就位",
        "unsampled" => "未取到检查线，待核",
        "locked" => "所查方向拆不开，待核",
        "blocked" => "有阻挡",
        "notSampled" => "未取到检查线",
        "noBlockObserved" => "检查线未见阻挡",
        _ => key,
    })
}

fn joined(v: &Value) -> String {
    list(v)
        .map(|s| {
            label(s)
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| s.to_string())
        })
        .collect::<Vec<_>>()
        .join("、")
}

pub(super) fn export(pid: &str, c: &graph::Checked, d: &Draft, id: &str) -> ApiResult<Output> {
    let sha = &c.graph["stepSha256"];
    let mut sources = vec![Source {
        kind: SourceKind::Cad,
        reference: format!("STEP {sha}"),
        note: Some(c.id.clone()),
    }];
    if !c.route.operations.is_empty() {
        sources.push(Source {
            kind: SourceKind::Routing,
            reference: format!("项目路线与直接分料登记 {}", c.id),
            note: None,
        });
    }
    if list(&c.graph["bom"]).next().is_some() {
        sources.push(Source {
            kind: SourceKind::Bom,
            reference: format!("生产 BOM 行号见物料核对，装配图 {}", c.id),
            note: None,
        });
    }
    let mut summary = vec![
        json!(["工艺路线与工序草稿", "结果", "核对条件"]),
        json!([
            "原工序",
            c.summary["route"]["readableOperations"],
            "保留原顺序；建议层级不替代项目路线"
        ]),
        json!([
            "工序动作",
            d.summary["steps"],
            "同层未推断先后，层级为空的动作暂不排入"
        ]),
        json!([
            "暂缓动作",
            d.summary["heldSteps"],
            "核对循环、倒置和分料冲突；其余动作也需工程师确认"
        ]),
        json!([
            "可比工序关系",
            c.summary["route"]["comparableEdges"],
            "无可比关系时无法判定路线一致性"
        ]),
        json!([
            "紧固位置",
            d.summary["tighteningPositions"],
            "编号为几何建议，未命中不代表工具可通过"
        ]),
        json!([
            "待核装配组",
            d.summary["deferredGroups"],
            "未推断先后，见待核装配组"
        ]),
        json!([
            "未定位实例",
            c.summary["coverage"]["unlocatedMatches"],
            "模型数不作为工序投料量"
        ]),
        json!([
            "工艺原格",
            d.summary["stageEvidence"],
            "未提供的阶段、力矩、老化条件待核，不默认适用"
        ]),
        json!(["STEP 摘要", sha]),
        json!(["装配图", c.id]),
        json!(["草稿依据", id]),
    ];
    let mut route = vec![json!([
        "原顺序",
        "工序号",
        "工序名称",
        "工序 ID",
        "不新增投料"
    ])];
    let mut steps = vec![json!([
        "候选层级",
        "建议动作",
        "被装件 / 后装件",
        "装配组",
        "杆件数",
        "工序依据",
        "原工序 ID",
        "原工序名称",
        "操作草稿",
        "自检与复核",
        "处理",
        "分组拆分",
        "组内警告",
        "紧固批次",
        "目标 BOM 行",
        "暂缓原因",
        "含前置杆件的批次（详见装配先后）",
        "另需先就位的杆件",
        "关联零件关系",
        "工程师意见"
    ])];
    let mut materials = vec![json!([
        "实例路径",
        "位置类型",
        "组号",
        "被装件",
        "交叉编号",
        "轴线检查",
        "BOM 行",
        "物料依据",
        "争用行",
        "层级",
        "工序依据",
        "原工序 ID",
        "紧固批次",
        "拟分配工序"
    ])];
    let mut bom = vec![json!([
        "生产 BOM 行",
        "单机数量",
        "关联模型数",
        "模型数差异",
        "身份可靠（可能另有冲突）",
        "争用",
        "冲突",
        "未定位"
    ])];
    let mut edges = vec![json!([
        "组号",
        "编号",
        "前置动作",
        "实例一",
        "后续动作",
        "实例二",
        "登记顺序",
        "工序一",
        "工序二",
        "动作环",
        "工序环",
        "轴线不完整",
        "轴向命中 mm"
    ])];
    let mut stages = vec![json!([
        "组号",
        "阶段",
        "候选力矩",
        "单位",
        "原格核对",
        "适用性",
        "原件",
        "包内文件",
        "表",
        "格",
        "摘要",
        "阶段前提待填"
    ])];
    let mut deferred = vec![json!([
        "组号",
        "依据",
        "被装件候选",
        "宿主",
        "模型件数",
        "警告"
    ])];
    let mut hints = vec![json!([
        "组号",
        "目标实例",
        "工序 ID",
        "名称",
        "依据",
        "匹配词",
        "工序限定词",
        "对象限定词"
    ])];
    let mut actions = vec![json!([
        "关系号",
        "实例一",
        "实例二",
        "BOM 行一",
        "BOM 行二",
        "实测截面数",
        "中间件",
        "动作草稿",
        "复核重点",
        "状态",
        "工序一登记",
        "工序二登记",
        "工序一依据",
        "工序二依据"
    ])];
    let mut sections = vec![json!([
        "关系号",
        "孔位索引",
        "依据",
        "外圆件或端面一",
        "孔件或端面二",
        "截面中心 mm",
        "轴线（非插入方向）",
        "外径 mm",
        "孔径 mm",
        "半径差 mm",
        "投影重叠 mm",
        "端面采样半径 mm",
        "径向检查",
        "中间件",
        "孔壁命中方向数",
        "径向检查不完整",
        "试移队列索引（从 0 起）",
        "同孔参与件数"
    ])];
    let mut paths = vec![json!([
        "关系号",
        "孔位",
        "试移件",
        "固定件",
        "退出方向",
        "反向装入方向",
        "判定（局部采样）",
        "步距 mm",
        "首个移位见证 mm（沿轴有符号）",
        "命中步号",
        "原位双内点 mm",
        "试移前内点 mm",
        "试移后内点 mm",
        "试移件内点数",
        "固定件内点数",
        "复核要求",
        "原位实体求交",
        "原位交集体积 mm³"
    ])];
    let mut neighbors = paths.clone();
    neighbors[0][6] = json!("判定（整机邻件采样）");
    if let Some(header) = neighbors[0].as_array_mut() {
        header.extend([
            json!("邻件送检点次（所有试移件共用）"),
            json!("范围内直属实体数"),
        ]);
    }
    let mut plans = vec![json!([
        "关系号",
        "孔位",
        "共同试移件",
        "装入方向",
        "内部原位重叠对",
        "内部原位未核对",
        "外部原位重叠",
        "条件性后装候选",
        "移位命中待核",
        "采样不足",
        "复核要求"
    ])];
    let mut conditional = vec![json!([
        "关系号",
        "孔位",
        "共同试移件",
        "装入方向",
        "先装成员",
        "后装候选",
        "先装登记工序 ID",
        "后装登记工序 ID",
        "登记顺序核对",
        "成立条件"
    ])];
    let mut reviews = vec![json!(["组号", "编号", "杆件", "命中实例", "核对类型"])];
    let mut sequence = vec![json!([
        "候选次序",
        "所属子装配（0 为整机）",
        "动作",
        "零件名称",
        "实例路径",
        "装入方向",
        "可选方向数",
        "该方向未参与求解的阻挡数",
        "最少命中检查线",
        "装配组",
        "件数",
        "杆头通道",
        "须先于这些后装件",
        "已在位的遮挡件",
        "装入时越过的窄接触件",
        "整体装入的子装配编号",
        "已登记工序 ID",
        "登记顺序不符处数",
        "登记顺序不符（最多列 16 处）",
        "工程师意见"
    ])];
    let mut exits = vec![json!([
        "实例路径",
        "名称",
        "未见阻挡的方向数",
        "各退出方向的判定、命中检查线与阻挡"
    ])];
    let mut overlaps = vec![json!([
        "类型",
        "实例一",
        "实例二",
        "名称",
        "沿检查线重叠 mm",
        "实例一被挡的退出方向",
        "阻挡带宽度上限 mm",
        "套管内孔半径须增加 mm",
        "已确认的可变形件",
        "复核要求"
    ])];
    for r in &d.rows {
        let g = &r["groupId"];
        match r["kind"].as_str() {
            Some("existing") => route.push(json!([
                r["position"],
                r["code"],
                r["operationName"],
                r["operationId"],
                r["noNewMaterial"]
            ])),
            Some("step") => {
                let (verb, groups) = if r["action"] == "install" {
                    (
                        if r["afterTightening"] == true {
                            "后装"
                        } else {
                            "就位"
                        },
                        json!(joined(&r["groups"])),
                    )
                } else {
                    ("紧固", g.clone())
                };
                steps.push(json!([
                    r["level"],
                    verb,
                    r["occurrence"],
                    groups,
                    r["count"],
                    label(&r["mapping"]),
                    r["operationId"],
                    r["operationName"],
                    r["instruction"],
                    r["check"],
                    if r["hold"] == true {
                        "暂缓"
                    } else {
                        "候选"
                    },
                    r["split"],
                    joined(&r["warnings"]),
                    r["batch"],
                    joined(&r["targetBomRows"]),
                    joined(&r["holdReasons"]),
                    joined(&r["prerequisiteBatches"]),
                    r["rodInstall"],
                    joined(&r["interfaces"]),
                    null
                ]));
            }
            Some("stage") => {
                sources.push(Source {
                    kind: SourceKind::CompanyStandard,
                    reference: format!(
                        "组 {g} · {} {} {}!{}",
                        r["path"], r["member"], r["sheet"], r["cell"]
                    ),
                    note: Some(r["sha256"].to_string()),
                });
                stages.push(json!([
                    g,
                    label(&r["stage"]),
                    r["torque"]["value"],
                    r["torque"]["unit"],
                    label(&r["issue"]),
                    "待确认",
                    r["path"],
                    r["member"],
                    r["sheet"],
                    r["cell"],
                    r["sha256"],
                    null
                ]));
            }
            Some("material") => materials.push(json!([
                r["occurrence"],
                label(&r["role"]),
                g,
                r["target"],
                r["number"],
                label(&r["access"]),
                r["bomRow"],
                label(&r["status"]),
                joined(&r["possibleRows"]),
                r["level"],
                label(&r["mapping"]),
                r["operationId"],
                r["batch"],
                null
            ])),
            Some("bom") => bom.push(json!([
                r["bomRow"],
                r["expected"],
                r["observed"],
                r["delta"],
                r["reliable"],
                r["contested"],
                r["conflicts"],
                r["unlocated"]
            ])),
            Some("dependency") => {
                let (a, b) = if r["relation"] == "placeBeforeTighten" {
                    ("就位", "紧固")
                } else {
                    ("紧固", "后装")
                };
                edges.push(json!([
                    g,
                    r["number"],
                    a,
                    r["before"],
                    b,
                    r["after"],
                    label(&r["routeStatus"]),
                    r["beforeOperation"]["id"],
                    r["afterOperation"]["id"],
                    r["actionCycle"],
                    r["operationCycle"],
                    r["partial"],
                    r["distanceMm"]
                ]));
            }
            Some("hint") => hints.push(json!([
                g,
                r["target"],
                r["operationId"],
                r["operationName"],
                label(&r["basis"]),
                r["term"],
                r["operationQualifier"],
                r["targetQualifier"]
            ])),
            Some("deferred") => deferred.push(json!([
                g,
                label(&r["basis"]),
                r["target"],
                joined(&r["hosts"]),
                r["count"],
                joined(&r["warnings"])
            ])),
            Some("insertionPath") => {
                let world = &r["world"];
                summary.push(json!([
                    if world.is_object() {
                        "整机环境试移"
                    } else {
                        "局部试移"
                    },
                    r["pathId"],
                    r["note"]
                ]));
                if world.is_object() {
                    summary.push(json!([
                        "范围内实体数（含试移件）",
                        world["bodyCount"],
                        format!(
                            "世界范围 mm [{}] 至 [{}]",
                            joined(&world["min"]),
                            joined(&world["max"])
                        )
                    ]));
                    for plan in list(&world["plans"]) {
                        let pairs =
                            |k: &str| list(&plan[k]).map(joined).collect::<Vec<_>>().join("；");
                        for t in list(&plan["trials"]) {
                            for edge in list(&t["conditionalOrder"]) {
                                let before = path(&edge["before"])?;
                                let after = path(&edge["after"])?;
                                let ops = &world["registeredOperations"];
                                conditional.push(json!([
                                    r["interfaceId"],
                                    r["site"],
                                    joined(&plan["members"]),
                                    joined(&t["insertionDirection"]),
                                    before,
                                    after,
                                    ops[before],
                                    ops[after],
                                    label(&edge["routeStatus"]),
                                    "仅在选用该组合和直入方向时复核，先核对原位冲突与预装条件。"
                                ]));
                            }
                            plans.push(json!([r["interfaceId"],r["site"],joined(&plan["members"]),joined(&t["insertionDirection"]),pairs("internalOverlap"),pairs("internalUnchecked"),joined(&t["baselineOverlap"]),joined(&t["installAfterCandidates"]),joined(&t["review"]),joined(&t["insufficientSamples"]),"先核原位与预装可行性。沿此方向直入时，按试移件、固定件和方向查两张试移表；未命中不保证可达。"]));
                        }
                    }
                }
                summary.push(json!([
                    "试移参考轴",
                    joined(&r["axis"]),
                    "首个见证的有符号位移沿此轴计量，取绝对值为退出距离"
                ]));
                summary.push(json!([
                    "每侧采样行程 mm",
                    r["travelMm"],
                    if r["partialInterface"] == true {
                        "原截面径向证据不完整，可能还有未列入的零件"
                    } else if world.is_object() {
                        "仅在上述行程内离散采样，未核实已退出整机"
                    } else {
                        "仅检查所列实例，不包含其他邻件"
                    }
                ]));
                summary.push(json!([
                    "试移范围",
                    joined(&r["participants"]),
                    "原位按设计姿态核对，命中步号乘以步距即退出距离；两侧分别复核"
                ]));
                for p in list(&r["pairs"]).chain(list(&world["pairs"])) {
                    let neighbor = list(&world["neighbors"]).find(|n| n["path"] == p["fixed"]);
                    for t in list(&p["trials"]) {
                        let (status, check) = match t["status"].as_str() {
                            Some("baselineOverlap") => {
                                ("原位已重叠", "先核对原始装配、简化建模与配合要求")
                            }
                            Some("shiftOverlap") => {
                                ("移位发现重叠", "核对反向直入时固定件是否应后装，或另选路径")
                            }
                            Some("baselineUnchecked") => {
                                ("移位命中，原位待核", "先核对原位交集，不能判为新增干涉")
                            }
                            Some("noSampleHit") => {
                                ("采样未命中", "未证明可通过，核对整机与连续路径")
                            }
                            _ => ("内部采样不足", "未取得两侧内点，不判定方向"),
                        };
                        let hits = list(&t["hitSteps"])
                            .map(Value::to_string)
                            .collect::<Vec<_>>()
                            .join("、");
                        let mut row = json!([
                            r["interfaceId"],
                            r["site"],
                            p["moving"],
                            p["fixed"],
                            joined(&t["exitDirection"]),
                            joined(&t["insertionDirection"]),
                            status,
                            r["pitchMm"],
                            t["firstWitness"]["offsetMm"],
                            hits,
                            joined(&p["baseline"]["movingPoint"]),
                            joined(&t["firstWitness"]["movingPoint"]),
                            joined(&t["firstWitness"]["fixedPoint"]),
                            p["movingInteriorPoints"],
                            p["fixedInteriorPoints"],
                            check,
                            match p["baselineCheck"]["status"].as_str() {
                                Some("overlap") => "正体积交集",
                                Some("noOverlapReported") => "未报告正交集",
                                _ => "未核实",
                            },
                            p["baselineCheck"]["volumeMm3"]
                        ]);
                        if let Some(n) = neighbor {
                            if let Some(cells) = row.as_array_mut() {
                                cells.extend([n["testedPoints"].clone(), n["bodies"].clone()]);
                            }
                            neighbors.push(row);
                        } else {
                            paths.push(row);
                        }
                    }
                }
            }
            Some("sequenceStep") => {
                let issues = list(&r["routeIssues"])
                    .map(|i| {
                        format!(
                            "{} 应先于 {}（{}）",
                            i["before"].as_str().unwrap_or_default(),
                            i["after"].as_str().unwrap_or_default(),
                            label(&i["routeStatus"]).as_str().unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("；");
                let operations = r["registeredOperations"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(_, v)| v.as_str())
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join("、");
                sequence.push(json!([
                    r["step"],
                    r["assembly"],
                    label(&r["action"]),
                    joined(&r["names"]),
                    joined(&r["parts"]),
                    joined(&r["insertionDirection"]),
                    r["openDirections"],
                    r["unplacedBlockers"],
                    r["ownLines"],
                    g,
                    r["memberCount"],
                    label(&r["access"]),
                    joined(&r["mustPrecede"]),
                    joined(&r["coveredBy"]),
                    joined(&r["narrowContacts"]),
                    r["subassembly"],
                    operations,
                    r["routeIssueCount"],
                    issues,
                    null
                ]));
            }
            Some("partPath") => {
                // 每件一行，避免大装配超过单份草稿的单元格上限。
                let directions = list(&r["directions"])
                    .map(|d| {
                        let mut text = format!(
                            "[{}] {}，{} 条线",
                            joined(&d["exitDirection"]),
                            label(&d["status"]).as_str().unwrap_or_default(),
                            d["lines"]
                        );
                        for (name, count, items) in [
                            ("零件", "blockerCount", "blockers"),
                            ("紧固组", "fastenerGroupCount", "fastenerGroups"),
                        ] {
                            if d[count] != 0 {
                                text += &format!("，{name} {} 个：{}", d[count], joined(&d[items]));
                            }
                        }
                        if d["unassignedCount"] != 0 {
                            text += &format!("，未归组实例 {} 个", d["unassignedCount"]);
                        }
                        text
                    })
                    .collect::<Vec<_>>()
                    .join("；");
                exits.push(json!([
                    r["occurrence"],
                    r["name"],
                    r["openDirections"],
                    directions
                ]));
            }
            Some("sequenceOverlap") => overlaps.push(json!([
                "浅重叠",
                r["a"],
                r["b"],
                joined(&r["names"]),
                r["depthMm"],
                null,
                null,
                null,
                null,
                "核对压缩量、配合要求或简化建模"
            ])),
            Some("sequenceContact") => overlaps.push(json!([
                if r["deformable"].is_array() {
                    "可变形件重叠"
                } else {
                    "窄接触"
                },
                r["a"],
                r["b"],
                joined(&r["names"]),
                r["depthMm"],
                joined(&r["exitDirection"]),
                r["widthMm"],
                r["expansionMm"],
                joined(&r["deformable"]),
                if r["deformable"].is_array() {
                    "核对压缩量、装入方法和装后状态"
                } else {
                    "核对过盈配合、边缘间隙或简化建模"
                }
            ])),
            Some("partAction") => actions.push(json!([
                r["interfaceId"],
                r["a"],
                r["b"],
                joined(&r["aBomRows"]),
                joined(&r["bBomRows"]),
                r["sections"],
                joined(&r["intermediate"]),
                r["instruction"],
                r["check"],
                "待核，未排序",
                r["aRegistration"]["operationId"],
                r["bRegistration"]["operationId"],
                label(&r["aRegistration"]["mapping"]),
                label(&r["bRegistration"]["mapping"])
            ])),
            Some("partInterface") => sections.push(json!([
                r["interfaceId"],
                r["site"],
                label(&r["relation"]),
                r["a"],
                r["b"],
                joined(&r["point"]),
                joined(&r["axis"]),
                r["outerDiameterMm"],
                r["boreDiameterMm"],
                r["radiusDifferenceMm"],
                r["axialOverlapMm"],
                r["sampleRadiusMm"],
                label(&r["radialStatus"]),
                joined(&r["intermediate"]),
                r["wallHits"],
                r["partial"],
                r["queueIndex"],
                r["participantCount"]
            ])),
            Some("review") => reviews.push(json!([
                g,
                r["number"],
                r["occurrence"],
                r["obstacle"]["occurrence"],
                r["obstacle"]["relation"]
            ])),
            _ => return Err(ApiError::internal("未知的工序草稿记录")),
        }
    }
    summary.push(json!([
        "几何检查跳过输入",
        c.summary["coverage"]["skippedInputs"],
        "未查位置与内核警告另核"
    ]));
    let order = &d.summary["sequence"];
    if order.is_object() {
        summary.push(json!([
            "整机装配顺序",
            order["steps"],
            "按最终位置反向直线拆解所得的几何候选，不替代工艺路线"
        ]));
        summary.push(json!([
            "所查方向拆不开的零件",
            order["lockedParts"],
            "须人工确定斜向、转动、柔性装入或核对建模"
        ]));
        summary.push(json!([
            "越过窄接触才能装入的步骤",
            order["stepsOverContacts"],
            "核对过盈配合或边缘间隙，见「重叠与窄接触」表"
        ]));
        summary.push(json!([
            "工程师确认的可变形件",
            order["deformableParts"],
            "求解时按 1 mm 上限越过其重叠，相关步骤仍须核对"
        ]));
        summary.push(json!([
            "各方向都未取到检查线的零件",
            order["unsampledParts"],
            "未判断先后"
        ]));
        summary.push(json!([
            "没有宿主零件的紧固组",
            order["groupsWithoutHostPart"],
            "未排入装配顺序"
        ]));
        summary.push(json!([
            "未归组的实例",
            order["unassignedInstances"],
            "不知道紧固对象或身份有冲突，未排入装配顺序"
        ]));
        summary.push(json!([
            "被在位零件遮住的紧固步骤",
            order["fastenStepsCovered"],
            "所列时点够不着，见「整机装配顺序」表的「已在位的遮挡件」列"
        ]));
        summary.push(json!([
            "未查杆头通道的紧固步骤",
            order["fastenStepsWithoutAccessCheck"],
            "时点只按宿主就位推得，须核对是否被后装件遮挡"
        ]));
        summary.push(json!([
            "检查线未达目标数的零件",
            order["partsBelowLineTarget"],
            "未见阻挡的结论依据较弱，优先复核"
        ]));
    }
    let parts = &c.summary["coverage"]["parts"];
    if parts.is_object() {
        summary.push(json!([
            "非紧固件关系",
            parts["instancePairs"],
            "仅核对孔口及同轴截面，待核动作不计入已排序工序，不重复投料"
        ]));
        summary.push(json!([
            "径向内核警告",
            parts["radialWarnings"],
            "采样未命中不排除夹层，半径差不是实际最小间隙"
        ]));
    }
    let mut grids = vec![
        ("草稿摘要", summary),
        ("原工艺路线", route),
        ("工序草稿", steps),
        ("候选用料", materials),
        ("物料核对", bom),
        ("装配先后", edges),
        ("阶段与力矩", stages),
        ("待核装配组", deferred),
        ("工序名称线索", hints),
        ("其他命中", reviews),
    ];
    if parts.is_object() {
        grids.extend([("零件动作待核", actions), ("零件截面证据", sections)]);
    }
    if paths.len() > 1 {
        grids.push(("轴向试移", paths));
    }
    if plans.len() > 1 {
        grids.extend([("整机邻件试移", neighbors), ("预装方案比较", plans)]);
    }
    if conditional.len() > 1 {
        grids.push(("条件装配顺序", conditional));
    }
    if sequence.len() > 1 {
        grids.extend([("整机装配顺序", sequence), ("批量装入路径", exits)]);
    }
    if overlaps.len() > 1 {
        grids.push(("重叠与窄接触", overlaps));
    }
    let sheets = grids
        .into_iter()
        .map(|(name, rows)| json!({"name":name,"rows":rows}))
        .collect::<Vec<_>>();
    office::export(
        pid.into(),
        false,
        json!({"title":"装配工艺路线与工序草稿","sources":sources,"sheets":sheets}),
    )
}
