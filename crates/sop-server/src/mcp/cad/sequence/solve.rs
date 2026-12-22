//! 从最终位置反向拆解，每步移出最小的可整体平移零件集，倒序即装配顺序。
//! 某方向的阻挡图中，强连通分量只能一起移动；没有指向外部阻挡的分量才能移出。
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub(super) struct Joint {
    pub hosts: BTreeSet<usize>,
    /// 这些零件在位时紧固件不能沿杆头方向取出。
    pub covers: BTreeSet<usize>,
}

pub(super) struct Problem {
    /// 拆解时同等条件下先移出数值较小的零件。
    pub size: Vec<f64>,
    /// `blockers[方向][移动件]`；方向 `d` 与 `d ^ 1` 相反。
    pub blockers: Vec<Vec<BTreeSet<usize>>>,
    /// `blockers` 中只有窄接触的部分。其他办法都拆不开时才越过。
    pub contacts: Vec<Vec<BTreeSet<usize>>>,
    /// `observed[方向][零件]` 为假时没有检查线命中该零件，不能据此判定可移出。
    pub observed: Vec<Vec<bool>>,
    pub joints: Vec<Joint>,
    /// `fastened[方向][移动件]`：挡住退出方向的紧固件，拆下后零件才能移出。
    pub fastened: Vec<Vec<BTreeSet<usize>>>,
    /// `unplaced[方向][移动件]`：该方向上不参与求解的阻挡数。都能移出时优先取较少的方向。
    pub unplaced: Vec<Vec<usize>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// 首件或子装配的基准件，没有可比的装入方向。
    Base(usize),
    /// 沿 `exit` 的反方向装入；`free` 是同样未见阻挡的退出方向数。
    Place {
        parts: Vec<usize>,
        exit: usize,
        free: usize,
    },
    Tighten(usize),
    /// 零件就位后够不着，须先把紧固件装到零件上。
    Prefit(usize),
    /// 所查方向都不能分开。
    Locked(Vec<usize>),
    /// 各方向都没有检查线命中，不能判断先后。
    Unsampled(Vec<usize>),
}

#[derive(Clone, Debug)]
pub(super) struct Step {
    pub action: Action,
    /// 所属子装配的编号，0 为整机。
    pub assembly: usize,
    /// 子装配整体装入时，对应其内部步骤的编号。
    pub inner: Option<usize>,
    /// 装入后才能安装的零件，来自所选方向的阻挡或对紧固件的遮挡。
    pub later: BTreeSet<usize>,
    /// 此时已在位、仍遮住该紧固件的零件。
    pub hidden: BTreeSet<usize>,
    /// 装入时要越过的窄接触件，此时已在位。
    pub crossed: BTreeSet<usize>,
}

pub(super) fn solve(p: Problem) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut next = 1;
    let (all, unseen): (BTreeSet<_>, BTreeSet<_>) =
        (0..p.size.len()).partition(|&n| p.observed.iter().any(|d| d[n]));
    let p = &p;
    // 有宿主未取到检查线时，不知道该宿主何时就位，紧固件随它一起待核。
    let (joints, pending): (BTreeSet<_>, BTreeSet<_>) =
        (0..p.joints.len()).partition(|&j| p.joints[j].hosts.is_subset(&all));
    // 子装配的内部步骤须排在其整体装入之前。
    let mut stack = vec![(all, joints, 0)];
    let mut blocks = Vec::new();
    while let Some((parts, joints, id)) = stack.pop() {
        blocks.push(peel(p, parts, joints, id, &mut next, &mut stack));
    }
    for mut block in blocks.into_iter().rev() {
        block.reverse();
        steps.extend(block);
    }
    let rest = (!unseen.is_empty()).then(|| {
        let parts = unseen.into_iter().collect();
        (Action::Unsampled(parts), BTreeSet::new())
    });
    // 排在最后时遮挡件都已在位。
    let pending = pending
        .into_iter()
        .map(|j| (Action::Tighten(j), p.joints[j].covers.clone()));
    steps.extend(
        rest.into_iter()
            .chain(pending)
            .map(|(action, hidden)| Step {
                action,
                assembly: 0,
                inner: None,
                later: BTreeSet::new(),
                hidden,
                crossed: BTreeSet::new(),
            }),
    );
    steps
}

fn peel(
    p: &Problem,
    mut left: BTreeSet<usize>,
    mut joints: BTreeSet<usize>,
    id: usize,
    next: &mut usize,
    inner: &mut Vec<(BTreeSet<usize>, BTreeSet<usize>, usize)>,
) -> Vec<Step> {
    let whole = left.clone();
    let step = |action, inner, later| Step {
        action,
        assembly: id,
        inner,
        later,
        hidden: BTreeSet::new(),
        crossed: BTreeSet::new(),
    };
    // 已移出的遮挡件在装配时排在后面，仍在位的已经先装好。
    let fasten = |action, j: usize, left: &BTreeSet<usize>| {
        let covers = p.joints[j].covers.intersection(&whole).copied();
        let (hidden, later) = covers.partition(|n| left.contains(n));
        Step {
            action,
            assembly: id,
            inner: None,
            later,
            hidden,
            crossed: BTreeSet::new(),
        }
    };
    let mut removed = Vec::new();
    while left.len() > 1 {
        let found = candidate(p, &left, &joints, false);
        let Some((parts, exit, free)) = found.or_else(|| candidate(p, &left, &joints, true)) else {
            break;
        };
        let mut before = Vec::new();
        let mut after = Vec::new();
        for &j in &joints {
            let joint = &p.joints[j];
            let blocking = parts.iter().any(|&a| p.fastened[exit][a].contains(&j));
            if !joint.hosts.is_subset(&parts) {
                if blocking || !joint.hosts.is_disjoint(&parts) {
                    before.push(j);
                }
            } else if parts.len() == 1 {
                // 只装在这一件上。就位后仍够得着才在就位后紧固，否则先装到零件上。
                if joint.covers.is_disjoint(&left) {
                    before.push(j);
                } else {
                    after.push(j);
                }
            }
        }
        for j in before {
            joints.remove(&j);
            removed.push(fasten(Action::Tighten(j), j, &left));
        }
        // 仍在位的阻挡只剩窄接触，已移出的排在后面。
        let (crossed, later) = parts
            .iter()
            .flat_map(|&a| p.blockers[exit][a].intersection(&whole))
            .filter(|b| !parts.contains(b))
            .partition(|b| left.contains(b));
        let nested = (parts.len() > 1).then(|| {
            let own: BTreeSet<_> = joints
                .iter()
                .copied()
                .filter(|&j| p.joints[j].hosts.is_subset(&parts))
                .collect();
            joints.retain(|j| !own.contains(j));
            let nested = *next;
            *next += 1;
            inner.push((parts.clone(), own, nested));
            nested
        });
        left.retain(|n| !parts.contains(n));
        let action = Action::Place {
            parts: parts.into_iter().collect(),
            exit,
            free,
        };
        removed.push(Step {
            crossed,
            ..step(action, nested, later)
        });
        for j in after {
            joints.remove(&j);
            removed.push(fasten(Action::Prefit(j), j, &left));
        }
    }
    for j in joints {
        removed.push(fasten(Action::Tighten(j), j, &left));
    }
    let rest: Vec<_> = left.into_iter().collect();
    match rest.as_slice() {
        [] => (),
        [one] => removed.push(step(Action::Base(*one), None, BTreeSet::new())),
        _ => removed.push(step(Action::Locked(rest), None, BTreeSet::new())),
    }
    removed
}

/// 选总尺寸最小的可移出集，让大件留作基准。整个剩余集一起平移不算拆解。
/// `cross` 为真时窄接触不算阻挡。
fn candidate(
    p: &Problem,
    left: &BTreeSet<usize>,
    joints: &BTreeSet<usize>,
    cross: bool,
) -> Option<(BTreeSet<usize>, usize, usize)> {
    let mut tied = BTreeMap::<usize, BTreeSet<usize>>::new();
    for &j in joints {
        let joint = &p.joints[j];
        if joint.covers.is_disjoint(left) {
            continue;
        }
        for &a in joint.hosts.intersection(left) {
            tied.entry(a)
                .or_default()
                .extend(joint.hosts.intersection(left).filter(|&&b| b != a));
        }
    }
    let mut found = BTreeMap::<BTreeSet<usize>, Vec<usize>>::new();
    for d in 0..p.blockers.len() {
        let edges = |a: usize| {
            p.blockers[d][a]
                .intersection(left)
                .filter(move |b| !(cross && p.contacts[d][a].contains(b)))
                .chain(tied.get(&a).into_iter().flatten())
                .chain(p.fastened[d][a].intersection(joints).flat_map(move |&j| {
                    // 遮挡件在位时紧固件拆不下来，移动件只能随其宿主一起移出；
                    // 宿主自己移动时，紧固件随行并受遮挡件阻挡。
                    let Joint { hosts, covers } = &p.joints[j];
                    let held = !covers.is_disjoint(left);
                    let next = if hosts.contains(&a) { covers } else { hosts };
                    next.intersection(left).filter(move |_| held)
                }))
                .copied()
                .filter(move |&b| b != a)
        };
        for set in sinks(left, edges) {
            if set.len() < left.len() && set.iter().all(|&n| p.observed[d][n]) {
                found.entry(set).or_default().push(d);
            }
        }
    }
    let size = |set: &BTreeSet<usize>| set.iter().map(|&n| p.size[n]).sum::<f64>();
    found
        .into_iter()
        .min_by(|(a, _), (b, _)| {
            size(a)
                .total_cmp(&size(b))
                .then_with(|| a.len().cmp(&b.len()))
                .then_with(|| a.cmp(b))
        })
        .and_then(|(set, dirs)| {
            let unplaced = |d: usize| set.iter().map(|&n| p.unplaced[d][n]).sum::<usize>();
            let crossed = |d: usize| {
                let blocking = set
                    .iter()
                    .flat_map(|&n| p.blockers[d][n].intersection(left));
                blocking.filter(|b| !set.contains(b)).count()
            };
            let cost = |&d: &usize| (crossed(d), unplaced(d));
            let exit = dirs.iter().copied().min_by_key(cost)?;
            Some((set, exit, dirs.len()))
        })
}

/// 没有出边的强连通分量。
fn sinks<I: Iterator<Item = usize>>(
    nodes: &BTreeSet<usize>,
    edges: impl Fn(usize) -> I,
) -> Vec<BTreeSet<usize>> {
    let mut reverse = BTreeMap::<usize, Vec<usize>>::new();
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    for &root in nodes {
        let mut stack = vec![(root, false)];
        while let Some((n, exit)) = stack.pop() {
            if exit {
                order.push(n);
            } else if seen.insert(n) {
                stack.push((n, true));
                for m in edges(n) {
                    reverse.entry(m).or_default().push(n);
                    stack.push((m, false));
                }
            }
        }
    }
    seen.clear();
    let mut result = Vec::new();
    for root in order.into_iter().rev() {
        let mut set = BTreeSet::new();
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if seen.insert(n) {
                set.insert(n);
                stack.extend(reverse.get(&n).into_iter().flatten().copied());
            }
        }
        if !set.is_empty() && set.iter().all(|&n| edges(n).all(|m| set.contains(&m))) {
            result.push(set);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(n: usize, up: &[(usize, usize)], joints: Vec<Joint>) -> Problem {
        let mut blockers = vec![vec![BTreeSet::new(); n]; 2];
        for &(a, b) in up {
            blockers[0][a].insert(b);
            blockers[1][b].insert(a);
        }
        Problem {
            size: (0..n).map(|i| (n - i) as f64).collect(),
            blockers,
            contacts: vec![vec![BTreeSet::new(); n]; 2],
            observed: vec![vec![true; n]; 2],
            joints,
            fastened: vec![vec![BTreeSet::new(); n]; 2],
            unplaced: vec![vec![0; n]; 2],
        }
    }

    fn placed(steps: &[Step]) -> Vec<Vec<usize>> {
        steps
            .iter()
            .filter_map(|s| match &s.action {
                Action::Base(n) => Some(vec![*n]),
                Action::Place { parts, .. } => Some(parts.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn cover_waits_until_the_joint_below_it_is_tightened() {
        // 0 底座、1 板、2 盖；盖遮住板与底座的紧固件。
        let joint = Joint {
            hosts: BTreeSet::from([0, 1]),
            covers: BTreeSet::from([2]),
        };
        let mut p = problem(3, &[(0, 1), (0, 2), (1, 2)], vec![joint]);
        // 底座向下没有阻挡，但盖在位时紧固件把它和板连在一起。
        p.size = vec![9., 5., 7.];
        let steps = solve(p);
        assert_eq!(placed(&steps), [vec![0], vec![1], vec![2]]);
        assert_eq!(steps[2].action, Action::Tighten(0));
        assert_eq!(steps[2].later, BTreeSet::from([2]));
        assert_eq!(steps[1].later, BTreeSet::from([2]));
    }

    #[test]
    fn interlocked_pair_moves_as_a_subassembly_and_stays_locked_inside() {
        // 1 与 2 在两个方向互相阻挡，只能一起离开 0。
        let mut p = problem(3, &[(0, 1), (1, 2), (2, 1)], vec![]);
        p.size[0] = 9.;
        let steps = solve(p);
        let inner = steps
            .iter()
            .position(|s| s.action == Action::Locked(vec![1, 2]));
        let outer = steps
            .iter()
            .position(|s| matches!(&s.action, Action::Place { parts, .. } if parts == &[1, 2]));
        assert!(inner.is_some() && inner < outer);
        assert_eq!(outer.and_then(|i| steps[i].inner), Some(1));
        assert_eq!(steps.iter().filter(|s| s.assembly == 0).count(), 2);
    }

    #[test]
    fn single_host_fastener_follows_its_part_or_is_fitted_first_when_covered() {
        for (covers, at, action) in [
            (BTreeSet::new(), 2, Action::Tighten(0)),
            (BTreeSet::from([0]), 1, Action::Prefit(0)),
        ] {
            let joint = Joint {
                hosts: BTreeSet::from([1]),
                covers,
            };
            let steps = solve(problem(2, &[(0, 1)], vec![joint]));
            assert_eq!(steps[0].action, Action::Base(0));
            assert_eq!(steps[at].action, action);
            // 遮挡件 0 已先就位，不能再写成后装件。
            assert!(steps[at].later.is_empty());
        }
    }

    #[test]
    fn fastener_in_the_way_is_fitted_after_the_part_it_blocks() {
        let joint = Joint {
            hosts: BTreeSet::from([0]),
            covers: BTreeSet::new(),
        };
        let mut p = problem(2, &[(0, 1)], vec![joint]);
        p.fastened[0][1].insert(0);
        let steps = solve(p);
        assert_eq!(placed(&steps), [vec![0], vec![1]]);
        assert_eq!(steps[2].action, Action::Tighten(0));
    }

    #[test]
    fn unsampled_parts_are_not_reported_as_free() {
        let mut p = problem(2, &[], vec![]);
        p.observed = vec![vec![false; 2]; 2];
        let steps = solve(p);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].action, Action::Unsampled(vec![0, 1]));
    }

    #[test]
    fn cover_never_leaves_through_the_fastener_it_hides() {
        // 紧固件连接 0 与 1，被罩 2 遮住，并在方向 0 挡住 2。
        let joint = Joint {
            hosts: BTreeSet::from([0, 1]),
            covers: BTreeSet::from([2]),
        };
        let mut p = problem(3, &[], vec![joint]);
        p.size = vec![9., 8., 1.];
        p.fastened[0][2].insert(0);
        let steps = solve(p);
        let at = |f: &dyn Fn(&Action) -> bool| steps.iter().position(|s| f(&s.action));
        let tighten = at(&|a| *a == Action::Tighten(0));
        let cover = at(&|a| matches!(a, Action::Place { parts, exit: 1, .. } if parts == &[2]));
        assert!(tighten.is_some() && tighten < cover);
    }

    #[test]
    fn joint_with_an_unsampled_host_is_not_fitted_to_the_other_host() {
        let joint = Joint {
            hosts: BTreeSet::from([1, 2]),
            covers: BTreeSet::from([0]),
        };
        let mut p = problem(3, &[(0, 1)], vec![joint]);
        for d in &mut p.observed {
            d[2] = false;
        }
        let steps = solve(p);
        assert_eq!(placed(&steps), [vec![0], vec![1]]);
        assert_eq!(steps[2].action, Action::Unsampled(vec![2]));
        assert_eq!(steps[3].action, Action::Tighten(0));
        assert_eq!(steps[3].hidden, BTreeSet::from([0]));
    }

    #[test]
    fn fastener_hidden_inside_a_locked_set_names_its_cover() {
        let joint = Joint {
            hosts: BTreeSet::from([0]),
            covers: BTreeSet::from([1]),
        };
        let steps = solve(problem(2, &[(0, 1), (1, 0)], vec![joint]));
        assert_eq!(steps[0].action, Action::Locked(vec![0, 1]));
        assert_eq!(steps[1].hidden, BTreeSet::from([1]));
        assert!(steps[1].later.is_empty());
    }

    #[test]
    fn narrow_contact_is_crossed_only_when_nothing_else_comes_apart() {
        // 1 与 0 两侧互相阻挡，其中向上退出时只有窄接触；2 不受影响。
        let mut p = problem(3, &[(0, 1), (1, 0), (0, 2)], vec![]);
        p.contacts[0][1].insert(0);
        p.contacts[1][0].insert(1);
        let steps = solve(p);
        assert_eq!(placed(&steps), [vec![0], vec![1], vec![2]]);
        assert!(matches!(steps[1].action, Action::Place { exit: 0, .. }));
        assert_eq!(steps[1].crossed, BTreeSet::from([0]));
        // 0 已先就位，不能再写成后装件。
        assert!(steps[1].later.is_empty());
        assert!(steps[2].crossed.is_empty());

        // 另一方向没有阻挡时不越过窄接触。
        let mut p = problem(2, &[(1, 0)], vec![]);
        p.contacts[0][1].insert(0);
        p.contacts[1][0].insert(1);
        let steps = solve(p);
        assert!(matches!(steps[1].action, Action::Place { exit: 1, .. }));
        assert!(steps[1].crossed.is_empty());
    }

    #[test]
    fn direction_with_fewer_unplaced_blockers_is_preferred() {
        let mut p = problem(2, &[], vec![]);
        p.unplaced[0] = vec![1; 2];
        assert!(matches!(
            solve(p)[1].action,
            Action::Place {
                exit: 1,
                free: 2,
                ..
            }
        ));
    }
}
