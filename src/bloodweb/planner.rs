use super::*;

/// Dijkstra priority path planner (exact port of AutoBloodWeb's `path_planner.py`)
/// Returns `(next_step_node_id, full_dijkstra_route_node_ids, human_reason)`.
/// When `allow_center_autobuy` is true and `cfg.bw_use_center_node` is enabled and NO priority / perk / event
/// targets remain on the Bloodweb, returns `None` so the caller clicks the Center Auto-Buy node!
pub fn choose_next_node_ex(
    scan: &BwScanSummary,
    cfg: &Config,
    blacklisted: &HashSet<(i32, i32)>,
    allow_center_autobuy: bool,
) -> Option<(usize, Vec<usize>, String)> {
    let priorities = cfg.current_priorities();
    let prio_rank: HashMap<&str, usize> = priorities
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();

    let n = scan.nodes.len();
    if n <= 1 {
        return None;
    }

    let mut adj = vec![Vec::<usize>::new(); n];
    for &(a, b) in &scan.edges {
        if a < n && b < n {
            adj[a].push(b);
            adj[b].push(a);
        }
    }

    let is_blacklisted = |node: &BwNode| {
        let tol = (node.radius as f32 * 0.38).round().max(10.0) as i32;
        blacklisted
            .iter()
            .any(|&(bx, by)| (bx - node.x).abs() <= tol && (by - node.y).abs() <= tol)
    };

    // Weighted Dijkstra from all owned nodes (Center + Purchased):
    // Primary cost = hop count (~100/hop); secondary tie-breaker = cheaper BP cost (Brown 2000 BP
    // over Pink 5000 BP) and passing through other preferred/priority items on equal-hop routes!
    let step_cost = |node: &BwNode| -> usize {
        if matches!(node.state, BwNodeState::Center | BwNodeState::Purchased) {
            return 0;
        }
        let preferred = cfg.bw_priority_mode != 2
            && (node.icon_id.as_deref().is_some_and(|id| prio_rank.contains_key(id))
                || (cfg.bw_prefer_events && (node.is_event || node.rarity == "event"))
                || (cfg.bw_prefer_any_perk && node.is_perk));
        if preferred {
            return 96;
        }
        let bp_tie = match node.rarity.as_str() {
            "brown" | "event" => 0,
            "yellow" => 1,
            "green" => 2,
            "blue" => 3,
            "purple" => 4,
            "pink" => 5,
            _ => 3,
        };
        100 + bp_tie
    };
    let mut dist = vec![usize::MAX; n];
    let mut parent = vec![usize::MAX; n];
    let mut pq = BinaryHeap::new();
    for node in &scan.nodes {
        if matches!(node.state, BwNodeState::Center | BwNodeState::Purchased) {
            dist[node.id] = 0;
            pq.push((std::cmp::Reverse(0usize), node.id));
        }
    }
    while let Some((std::cmp::Reverse(d), u)) = pq.pop() {
        if d > dist[u] {
            continue;
        }
        for &v in &adj[u] {
            if is_blacklisted(&scan.nodes[v]) {
                continue;
            }
            let cost = step_cost(&scan.nodes[v]);
            if d + cost < dist[v] {
                dist[v] = d + cost;
                parent[v] = u;
                pq.push((std::cmp::Reverse(d + cost), v));
            }
        }
    }

    let route_to = |target: usize| -> Option<(usize, Vec<usize>)> {
        if dist[target] == usize::MAX {
            return None;
        }
        let mut chain = Vec::new();
        let mut cur = target;
        let mut step = target;
        chain.push(cur);
        while parent[cur] != usize::MAX {
            if !matches!(scan.nodes[cur].state, BwNodeState::Center | BwNodeState::Purchased) {
                step = cur;
            }
            cur = parent[cur];
            chain.push(cur);
        }
        chain.reverse();
        if scan.nodes[step].state == BwNodeState::Available && !is_blacklisted(&scan.nodes[step]) {
            Some((step, chain))
        } else {
            None
        }
    };

    let avail_nodes: Vec<&BwNode> = scan
        .nodes
        .iter()
        .filter(|n| n.state == BwNodeState::Available && !is_blacklisted(n))
        .collect();
    if avail_nodes.is_empty() {
        return None;
    }

    // Helper: route to a target node via Dijkstra, or if a connector edge was momentarily occluded,
    // pick the closest Available node toward that target so we NEVER ignore a priority item!
    let resolve_toward = |target: &BwNode| -> Option<(usize, Vec<usize>)> {
        if let Some(r) = route_to(target.id) {
            return Some(r);
        }
        if target.state == BwNodeState::Available && !is_blacklisted(target) {
            return Some((target.id, vec![0, target.id]));
        }
        avail_nodes
            .iter()
            .min_by_key(|a| (a.x - target.x).pow(2) + (a.y - target.y).pow(2))
            .map(|a| (a.id, vec![0, a.id, target.id]))
    };

    // Mode 2 ("Дешёвый престиж") skips user priorities & event/perk hunting and buys strictly cheapest nodes!
    if cfg.bw_priority_mode != 2 {
        // 1. Exact icon priorities from user's per-character priority list (strictly reachable first, then highest priority!)
        let mut best_prio: Option<(bool, usize, usize, usize, Vec<usize>, String)> = None;
        for node in &scan.nodes {
            if !matches!(node.state, BwNodeState::Available | BwNodeState::Locked) || is_blacklisted(node) {
                continue;
            }
            if let Some(ref iid) = node.icon_id {
                if let Some(&rank) = prio_rank.get(iid.as_str()) {
                    let raw_d = dist[node.id];
                    let unreachable = raw_d == usize::MAX && node.state != BwNodeState::Available;
                    let d = if node.state == BwNodeState::Available && raw_d == usize::MAX {
                        100
                    } else {
                        raw_d
                    };
                    if let Some((sid, chain)) = resolve_toward(node) {
                        let cand = (
                            unreachable,
                            rank,
                            d,
                            sid,
                            chain,
                            format!("Приоритет #{}: {}", rank + 1, node.icon_name),
                        );
                        if best_prio
                            .as_ref()
                            .map(|b| (cand.0, cand.1, cand.2) < (b.0, b.1, b.2))
                            .unwrap_or(true)
                        {
                            best_prio = Some(cand);
                        }
                    }
                }
            }
        }
        if let Some((_, _, _, sid, chain, reason)) = best_prio {
            return Some((sid, chain, reason));
        }

        // 2. "Event" or "Any Perk" preferences (supports both Available AND Locked via Dijkstra!)
        if cfg.bw_prefer_events {
            let mut best_ev: Option<(usize, usize, Vec<usize>, String)> = None;
            for node in &scan.nodes {
                if matches!(node.state, BwNodeState::Available | BwNodeState::Locked)
                    && (node.is_event || node.rarity == "event")
                    && !is_blacklisted(node)
                {
                    if let Some((sid, chain)) = resolve_toward(node) {
                        let d = if node.state == BwNodeState::Available && dist[node.id] == usize::MAX {
                            100
                        } else {
                            dist[node.id]
                        };
                        let lbl = if !node.icon_name.is_empty() {
                            format!("Ивент: {}", node.icon_name)
                        } else {
                            "Ивентовый предмет".into()
                        };
                        if best_ev.as_ref().map(|b| d < b.0).unwrap_or(true) {
                            best_ev = Some((d, sid, chain, lbl));
                        }
                    }
                }
            }
            if let Some((_, sid, chain, lbl)) = best_ev {
                return Some((sid, chain, lbl));
            }
        }
        if cfg.bw_prefer_any_perk {
            let mut best_pk: Option<(usize, usize, Vec<usize>)> = None;
            for node in &scan.nodes {
                if matches!(node.state, BwNodeState::Available | BwNodeState::Locked)
                    && node.is_perk
                    && !is_blacklisted(node)
                {
                    if let Some((sid, chain)) = resolve_toward(node) {
                        let d = if node.state == BwNodeState::Available && dist[node.id] == usize::MAX {
                            100
                        } else {
                            dist[node.id]
                        };
                        if best_pk.as_ref().map(|b| d < b.0).unwrap_or(true) {
                            best_pk = Some((d, sid, chain));
                        }
                    }
                }
            }
            if let Some((_, sid, chain)) = best_pk {
                return Some((sid, chain, "Любой перк".into()));
            }
        }
    }

    // 3. NO priority / event / perk targets remain on this Bloodweb!
    // If "Авто-покупка через центр" is enabled & available, return None so the controller
    // clicks the Center Node to auto-complete the ENTIRE rest of this level in 1 click!
    if allow_center_autobuy && cfg.bw_use_center_node && cfg.bw_priority_mode != 2 {
        return None;
    }

    // 4. Fallback node selection (used when Center Auto-Buy is off or not yet unlocked on level 1-9, or Cheap Prestige)
    choose_fallback_node(scan, cfg, &avail_nodes, &route_to)
}

pub(super) fn choose_fallback_node<F>(
    _scan: &BwScanSummary,
    cfg: &Config,
    avail: &[&BwNode],
    route_to: &F,
) -> Option<(usize, Vec<usize>, String)>
where
    F: Fn(usize) -> Option<(usize, Vec<usize>)>,
{
    if avail.is_empty() {
        return None;
    }

    if matches!(cfg.bw_priority_mode, 1 | 2) {
        // Event & brown nodes both cost 2,000 BP (cheapest), pink costs 5,000 BP!
        let cheap = ["brown", "event", "yellow", "green", "blue", "purple", "pink", "unknown"];
        let best = avail
            .iter()
            .copied()
            .min_by_key(|n| cheap.iter().position(|&r| r == n.rarity).unwrap_or(99))
            .unwrap();
        let chain = route_to(best.id).map(|(_, c)| c).unwrap_or_else(|| vec![0, best.id]);
        return Some((best.id, chain, format!("Дешёвый узел ({})", best.rarity)));
    }

    let best = avail
        .iter()
        .copied()
        .min_by_key(|n| {
            let key = if n.is_perk { "perk" } else { n.rarity.as_str() };
            cfg.bw_rarity_order
                .iter()
                .position(|r| r == key)
                .unwrap_or_else(|| {
                    cfg.bw_rarity_order
                        .iter()
                        .position(|r| r == &n.rarity)
                        .unwrap_or(99)
                })
        })
        .unwrap();
    let chain = route_to(best.id).map(|(_, c)| c).unwrap_or_else(|| vec![0, best.id]);
    Some((
        best.id,
        chain,
        if !best.icon_name.is_empty() {
            format!("Филлер: {}", best.icon_name)
        } else {
            format!("Филлер ({})", best.rarity)
        },
    ))
}

/// Convenience wrapper for UI preview & tests (shows Center Auto-Buy when priorities are exhausted)
pub fn choose_next_node(
    scan: &BwScanSummary,
    cfg: &Config,
    blacklisted: &HashSet<(i32, i32)>,
) -> Option<(usize, Vec<usize>, String)> {
    choose_next_node_ex(scan, cfg, blacklisted, true)
}

