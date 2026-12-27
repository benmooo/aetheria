use std::cell::{Cell, RefCell};

use aetheria_gameplay::{
    BehaviorTree, BtBlackboard, BtNode, BtNodeKind, BtStatus, BtTrace, GoapAction, GoapError,
    GoapPlan, GoapPlanner, GoapWorldState,
};

fn state(pairs: &[(&str, bool)]) -> GoapWorldState {
    GoapWorldState::from_pairs(pairs.iter().copied())
}

fn action(
    name: &str,
    preconditions: &[(&str, bool)],
    effects: &[(&str, bool)],
    cost: u32,
) -> GoapAction {
    GoapAction::new(name, state(preconditions), state(effects), cost)
}

fn trace_summary(tree: &BehaviorTree) -> Vec<(Option<String>, BtStatus)> {
    tree.trace()
        .events()
        .iter()
        .map(|event| (event.label.clone(), event.status))
        .collect()
}

#[test]
fn condition_action_selector_and_inverter_use_blackboard() {
    let root = BtNode::selector(vec![
        BtNode::sequence(vec![
            BtNode::condition("has_target"),
            BtNode::action("attack"),
        ]),
        BtNode::action("patrol"),
    ]);
    let mut tree = BehaviorTree::new(root);
    assert_eq!(tree.node_count(), 5);

    let mut board = BtBlackboard::new();
    let calls = RefCell::new(Vec::new());
    let mut actions = |name: &str, _board: &mut BtBlackboard| -> BtStatus {
        calls.borrow_mut().push(name.to_string());
        BtStatus::Success
    };

    assert_eq!(tree.tick(&mut board, &mut actions), BtStatus::Success);
    assert_eq!(*calls.borrow(), vec!["patrol"]);
    assert_eq!(tree.last_status(), Some(BtStatus::Success));
    assert_eq!(tree.tick_count(), 1);
    let trace = tree.trace();
    assert_eq!(trace.root_status(), Some(BtStatus::Success));
    assert!(!trace.is_truncated());
    assert_eq!(
        trace
            .events()
            .iter()
            .map(|event| (
                event.node_id,
                event.depth,
                event.kind,
                event.label.as_deref(),
                event.status
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                2,
                2,
                BtNodeKind::Condition,
                Some("has_target"),
                BtStatus::Failure
            ),
            (1, 1, BtNodeKind::Sequence, None, BtStatus::Failure),
            (4, 1, BtNodeKind::Action, Some("patrol"), BtStatus::Success),
            (0, 0, BtNodeKind::Selector, None, BtStatus::Success),
        ]
    );

    calls.borrow_mut().clear();
    board.set("has_target", true);
    board.set("unused", false);
    assert_eq!(tree.tick(&mut board, &mut actions), BtStatus::Success);
    assert_eq!(*calls.borrow(), vec!["attack"]);
    assert_eq!(
        trace_summary(&tree),
        vec![
            (Some("has_target".to_string()), BtStatus::Success),
            (Some("attack".to_string()), BtStatus::Success),
            (None, BtStatus::Success),
            (None, BtStatus::Success),
        ]
    );
    assert_eq!(board.get("unused"), Some(false));
    assert!(board.is_true("has_target"));
    assert!(!BtBlackboard::new().is_true("has_target"));
    assert_eq!(board.remove("unused"), Some(false));

    // Inverter maps Success <-> Failure and passes Running through.
    let mut inverted = BehaviorTree::new(BtNode::inverter(BtNode::condition("calm")));
    let mut noop = |_name: &str, _board: &mut BtBlackboard| BtStatus::Success;
    assert_eq!(inverted.tick(&mut board, &mut noop), BtStatus::Success);
    board.set("calm", true);
    assert_eq!(inverted.tick(&mut board, &mut noop), BtStatus::Failure);

    let mut waiting = BehaviorTree::new(BtNode::inverter(BtNode::action("wait")));
    let mut running = |_name: &str, _board: &mut BtBlackboard| BtStatus::Running;
    assert_eq!(waiting.tick(&mut board, &mut running), BtStatus::Running);
    assert_eq!(
        trace_summary(&waiting),
        vec![
            (Some("wait".to_string()), BtStatus::Running),
            (None, BtStatus::Running),
        ]
    );
}

#[test]
fn sequence_resumes_running_child_without_restarting_earlier_siblings() {
    let root = BtNode::sequence(vec![
        BtNode::action("move"),
        BtNode::action("attack"),
        BtNode::action("loot"),
    ]);
    let mut tree = BehaviorTree::new(root);
    let mut board = BtBlackboard::new();
    let calls = RefCell::new(Vec::new());
    let move_calls = Cell::new(0u32);
    let mut actions = |name: &str, _board: &mut BtBlackboard| -> BtStatus {
        calls.borrow_mut().push(name.to_string());
        if name == "move" {
            let count = move_calls.get() + 1;
            move_calls.set(count);
            if count == 1 {
                BtStatus::Running
            } else {
                BtStatus::Success
            }
        } else {
            BtStatus::Success
        }
    };

    assert_eq!(tree.tick(&mut board, &mut actions), BtStatus::Running);
    assert_eq!(*calls.borrow(), vec!["move"]);
    assert_eq!(
        trace_summary(&tree),
        vec![
            (Some("move".to_string()), BtStatus::Running),
            (None, BtStatus::Running),
        ]
    );

    calls.borrow_mut().clear();
    assert_eq!(tree.tick(&mut board, &mut actions), BtStatus::Success);
    assert_eq!(*calls.borrow(), vec!["move", "attack", "loot"]);
    assert_eq!(
        trace_summary(&tree),
        vec![
            (Some("move".to_string()), BtStatus::Success),
            (Some("attack".to_string()), BtStatus::Success),
            (Some("loot".to_string()), BtStatus::Success),
            (None, BtStatus::Success),
        ]
    );
    assert_eq!(tree.tick_count(), 2);

    // A completed sequence restarts from its first child on the next tick.
    calls.borrow_mut().clear();
    assert_eq!(tree.tick(&mut board, &mut actions), BtStatus::Success);
    assert_eq!(*calls.borrow(), vec!["move", "attack", "loot"]);
    assert_eq!(move_calls.get(), 3);
}

#[test]
fn selector_resumes_running_child_and_resets_after_terminal_status() {
    let root = BtNode::selector(vec![BtNode::action("try"), BtNode::action("fallback")]);
    let mut tree = BehaviorTree::new(root);
    let mut board = BtBlackboard::new();
    let calls = RefCell::new(Vec::new());
    let try_calls = Cell::new(0u32);
    let mut actions = |name: &str, _board: &mut BtBlackboard| -> BtStatus {
        calls.borrow_mut().push(name.to_string());
        if name == "try" {
            let count = try_calls.get() + 1;
            try_calls.set(count);
            match count {
                1 | 2 => BtStatus::Running,
                3 => BtStatus::Failure,
                _ => BtStatus::Running,
            }
        } else {
            BtStatus::Success
        }
    };

    assert_eq!(tree.tick(&mut board, &mut actions), BtStatus::Running);
    assert_eq!(*calls.borrow(), vec!["try"]);
    calls.borrow_mut().clear();
    assert_eq!(tree.tick(&mut board, &mut actions), BtStatus::Running);
    assert_eq!(*calls.borrow(), vec!["try"]);
    assert_eq!(try_calls.get(), 2);

    calls.borrow_mut().clear();
    assert_eq!(tree.tick(&mut board, &mut actions), BtStatus::Success);
    assert_eq!(*calls.borrow(), vec!["try", "fallback"]);
    assert_eq!(
        trace_summary(&tree),
        vec![
            (Some("try".to_string()), BtStatus::Failure),
            (Some("fallback".to_string()), BtStatus::Success),
            (None, BtStatus::Success),
        ]
    );

    // After success the selector starts over from its first child.
    calls.borrow_mut().clear();
    assert_eq!(tree.tick(&mut board, &mut actions), BtStatus::Running);
    assert_eq!(*calls.borrow(), vec!["try"]);
}

#[test]
fn repeat_counts_successes_once_per_tick_and_resets_on_failure() {
    let mut tree = BehaviorTree::new(BtNode::repeat(BtNode::action("step"), 3));
    let mut board = BtBlackboard::new();
    let calls = Cell::new(0u32);
    let mut step = |_name: &str, _board: &mut BtBlackboard| -> BtStatus {
        calls.set(calls.get() + 1);
        BtStatus::Success
    };

    assert_eq!(tree.tick(&mut board, &mut step), BtStatus::Running);
    assert_eq!(calls.get(), 1);
    assert_eq!(tree.tick(&mut board, &mut step), BtStatus::Running);
    assert_eq!(calls.get(), 2);
    assert_eq!(tree.tick(&mut board, &mut step), BtStatus::Success);
    assert_eq!(calls.get(), 3);
    assert_eq!(
        trace_summary(&tree),
        vec![
            (Some("step".to_string()), BtStatus::Success),
            (None, BtStatus::Success),
        ]
    );
    // The next repeat cycle starts from zero again.
    assert_eq!(tree.tick(&mut board, &mut step), BtStatus::Running);
    assert_eq!(calls.get(), 4);

    // Child Running preserves the completed iteration count.
    let mut work_tree = BehaviorTree::new(BtNode::repeat(BtNode::action("work"), 2));
    let work_calls = Cell::new(0u32);
    let mut work = |_name: &str, _board: &mut BtBlackboard| -> BtStatus {
        let count = work_calls.get() + 1;
        work_calls.set(count);
        if count == 1 {
            BtStatus::Running
        } else {
            BtStatus::Success
        }
    };
    assert_eq!(work_tree.tick(&mut board, &mut work), BtStatus::Running);
    assert_eq!(work_tree.tick(&mut board, &mut work), BtStatus::Running);
    assert_eq!(work_tree.tick(&mut board, &mut work), BtStatus::Success);
    assert_eq!(work_calls.get(), 3);

    // Child failure resets the repeat count back to zero.
    let mut flaky_tree = BehaviorTree::new(BtNode::repeat(BtNode::action("flaky"), 2));
    let flaky_calls = Cell::new(0u32);
    let mut flaky = |_name: &str, _board: &mut BtBlackboard| -> BtStatus {
        let count = flaky_calls.get() + 1;
        flaky_calls.set(count);
        match count {
            2 => BtStatus::Failure,
            _ => BtStatus::Success,
        }
    };
    assert_eq!(flaky_tree.tick(&mut board, &mut flaky), BtStatus::Running);
    assert_eq!(flaky_tree.tick(&mut board, &mut flaky), BtStatus::Failure);
    // If the count had not been reset, this success would complete the repeat.
    assert_eq!(flaky_tree.tick(&mut board, &mut flaky), BtStatus::Running);
    assert_eq!(flaky_tree.tick(&mut board, &mut flaky), BtStatus::Success);

    // Zero iterations succeeds immediately without ticking the child.
    let mut zero_tree = BehaviorTree::new(BtNode::repeat(BtNode::action("never"), 0));
    let never_calls = Cell::new(0u32);
    let mut never = |_name: &str, _board: &mut BtBlackboard| -> BtStatus {
        never_calls.set(never_calls.get() + 1);
        BtStatus::Success
    };
    assert_eq!(zero_tree.tick(&mut board, &mut never), BtStatus::Success);
    assert_eq!(never_calls.get(), 0);
    assert_eq!(trace_summary(&zero_tree), vec![(None, BtStatus::Success)]);
}

#[test]
fn trace_capacity_bounds_events_and_reset_restores_initial_state() {
    let root = BtNode::sequence(vec![
        BtNode::condition("a"),
        BtNode::condition("b"),
        BtNode::condition("c"),
    ]);
    let mut board = BtBlackboard::new();
    board.set("a", true);
    board.set("b", true);
    board.set("c", true);
    let mut noop = |_name: &str, _board: &mut BtBlackboard| BtStatus::Success;

    let mut bounded = BehaviorTree::with_trace_capacity(root.clone(), 2);
    assert_eq!(bounded.tick(&mut board, &mut noop), BtStatus::Success);
    let trace = bounded.trace();
    assert_eq!(trace.capacity(), 2);
    assert_eq!(trace.events().len(), 2);
    assert_eq!(trace.dropped_events(), 2);
    assert!(trace.is_truncated());
    assert_eq!(trace.root_status(), Some(BtStatus::Success));
    assert_eq!(
        trace_summary(&bounded),
        vec![
            (Some("a".to_string()), BtStatus::Success),
            (Some("b".to_string()), BtStatus::Success),
        ]
    );
    let encoded_trace = serde_json::to_string(trace).unwrap();
    let decoded_trace: BtTrace = serde_json::from_str(&encoded_trace).unwrap();
    assert_eq!(&decoded_trace, trace);

    let first_summary = trace_summary(&bounded);
    bounded.reset();
    assert_eq!(bounded.tick_count(), 0);
    assert_eq!(bounded.last_status(), None);
    assert!(bounded.trace().events().is_empty());
    assert_eq!(bounded.trace().root_status(), None);
    assert_eq!(bounded.trace().dropped_events(), 0);
    assert_eq!(bounded.tick(&mut board, &mut noop), BtStatus::Success);
    assert_eq!(trace_summary(&bounded), first_summary);

    // Resetting also clears Repeat progress.
    let mut repeat = BehaviorTree::new(BtNode::repeat(BtNode::action("hit"), 2));
    let hit_calls = Cell::new(0u32);
    let mut hit = |_name: &str, _board: &mut BtBlackboard| -> BtStatus {
        hit_calls.set(hit_calls.get() + 1);
        BtStatus::Success
    };
    assert_eq!(repeat.tick(&mut board, &mut hit), BtStatus::Running);
    repeat.reset();
    assert_eq!(repeat.tick(&mut board, &mut hit), BtStatus::Running);
    assert_eq!(hit_calls.get(), 2);
    assert_eq!(repeat.tick(&mut board, &mut hit), BtStatus::Success);
}

#[test]
fn behavior_tree_is_deterministic_and_serializable() {
    let root = BtNode::selector(vec![
        BtNode::sequence(vec![
            BtNode::condition("ready"),
            BtNode::repeat(BtNode::action("hit"), 2),
        ]),
        BtNode::action("idle"),
    ]);
    let mut board_a = BtBlackboard::new();
    let mut board_b = BtBlackboard::new();
    board_a.set("ready", true);
    board_b.set("ready", true);
    let mut tree_a = BehaviorTree::new(root.clone());
    let mut tree_b = BehaviorTree::new(root);
    assert_eq!(tree_a, tree_b);

    let log_a = RefCell::new(Vec::new());
    let log_b = RefCell::new(Vec::new());
    let mut actions_a = |name: &str, _board: &mut BtBlackboard| -> BtStatus {
        log_a.borrow_mut().push(name.to_string());
        BtStatus::Success
    };
    let mut actions_b = |name: &str, _board: &mut BtBlackboard| -> BtStatus {
        log_b.borrow_mut().push(name.to_string());
        BtStatus::Success
    };
    for _ in 0..4 {
        let status_a = tree_a.tick(&mut board_a, &mut actions_a);
        let status_b = tree_b.tick(&mut board_b, &mut actions_b);
        assert_eq!(status_a, status_b);
    }
    assert_eq!(*log_a.borrow(), *log_b.borrow());
    assert_eq!(*log_a.borrow(), vec!["hit", "hit", "hit", "hit"]);
    assert_eq!(
        serde_json::to_string(tree_a.trace()).unwrap(),
        serde_json::to_string(tree_b.trace()).unwrap()
    );
    assert_eq!(tree_a, tree_b);

    // Node tree, blackboard, and status round-trip through JSON.
    let node = BtNode::selector(vec![
        BtNode::sequence(vec![
            BtNode::condition("ready"),
            BtNode::inverter(BtNode::action("stunned")),
        ]),
        BtNode::repeat(BtNode::action("idle"), 2),
    ]);
    let node_json = serde_json::to_string(&node).unwrap();
    let node_back: BtNode = serde_json::from_str(&node_json).unwrap();
    assert_eq!(node_back, node);
    let board_json = serde_json::to_string(&board_a).unwrap();
    let board_back: BtBlackboard = serde_json::from_str(&board_json).unwrap();
    assert_eq!(board_back, board_a);
    let status_json = serde_json::to_string(&BtStatus::Running).unwrap();
    assert_eq!(status_json, "\"running\"");

    let _ = schemars::schema_for!(BtStatus);
    let _ = schemars::schema_for!(BtNode);
    let _ = schemars::schema_for!(BtTrace);
}

#[test]
fn goap_world_state_semantics_and_canonical_encoding() {
    let mut world = GoapWorldState::new();
    assert_eq!(world.get("a"), None);
    assert!(!world.is_true("a"));
    world.set("a", true);
    world.set("b", false);
    assert_eq!(world.get("a"), Some(true));
    assert_eq!(world.get("b"), Some(false));
    assert!(world.is_true("a"));
    assert!(!world.is_true("b"));

    let required = state(&[("a", true), ("c", false)]);
    assert!(world.satisfies(&required));
    assert!(!world.satisfies(&state(&[("a", true), ("c", true)])));

    let effects = state(&[("a", false), ("c", true)]);
    let next = world.apply(&effects);
    assert_eq!(next.get("a"), Some(false));
    assert!(!next.is_true("a"));
    assert!(next.is_true("c"));
    assert_eq!(next.get("b"), Some(false));
    assert_eq!(world.get("a"), Some(true));

    // Canonical keys ignore false facts and are independent of insertion order.
    let k1 = state(&[("b", true), ("a", true), ("x", false)]).canonical_key();
    let k2 = state(&[("a", true), ("b", true)]).canonical_key();
    assert_eq!(k1, k2);
    // Length prefixes prevent "ab" + "c" from colliding with "a" + "bc".
    let k3 = state(&[("ab", true), ("c", true)]).canonical_key();
    let k4 = state(&[("a", true), ("bc", true)]).canonical_key();
    assert_ne!(k3, k4);
    assert_eq!(GoapWorldState::new().canonical_key(), "");

    let entries: Vec<(&str, bool)> = world.iter().collect();
    assert_eq!(entries, vec![("a", true), ("b", false)]);
    let json = serde_json::to_string(&world).unwrap();
    let back: GoapWorldState = serde_json::from_str(&json).unwrap();
    assert_eq!(back, world);
    let built = GoapWorldState::new().with("a", true).with("b", false);
    assert_eq!(built, world);
    let _ = schemars::schema_for!(GoapWorldState);
}

#[test]
fn goap_plans_multi_step_goal_and_returns_empty_when_already_satisfied() {
    let planner = GoapPlanner::default();
    let actions = vec![
        action("chop_wood", &[], &[("wood", true)], 2),
        action("mine_iron", &[], &[("iron", true)], 2),
        action(
            "craft_axe",
            &[("wood", true), ("iron", true)],
            &[("has_axe", true)],
            1,
        ),
        action("eat", &[("hungry", true)], &[("hungry", false)], 1),
    ];

    let start = GoapWorldState::new();
    let already = state(&[("wood", true), ("iron", true)]);
    let same_goal = state(&[("has_axe", false), ("wood", true)]);
    let empty_plan = planner.plan(&already, &same_goal, &actions).unwrap();
    assert!(empty_plan.actions.is_empty());
    assert_eq!(empty_plan.total_cost, 0);
    assert_eq!(empty_plan.expanded_states, 0);
    assert_eq!(empty_plan.visited_states, 1);
    assert_eq!(empty_plan.states, vec![already.clone()]);
    let empty_goal = planner
        .plan(&start, &GoapWorldState::new(), &actions)
        .unwrap();
    assert!(empty_goal.actions.is_empty());

    let goal = state(&[("has_axe", true)]);
    let plan = planner.plan(&start, &goal, &actions).unwrap();
    assert_eq!(plan.actions, vec!["mine_iron", "chop_wood", "craft_axe"]);
    assert_eq!(plan.total_cost, 5);
    assert_eq!(plan.states.len(), plan.actions.len() + 1);
    assert_eq!(plan.states[0], start);
    assert!(plan.states.last().unwrap().satisfies(&goal));
    assert!(plan.states[2].is_true("wood"));
    assert!(plan.states[2].is_true("iron"));
    assert!(plan.visited_states >= 4);
    assert!(plan.expanded_states >= 3);

    let json = serde_json::to_string(&plan).unwrap();
    let back: GoapPlan = serde_json::from_str(&json).unwrap();
    assert_eq!(back, plan);
    let _ = schemars::schema_for!(GoapPlan);
}

#[test]
fn goap_prefers_cheaper_plans_and_honors_delete_effects() {
    let planner = GoapPlanner::new(64);
    let cheaper_actions = vec![
        action("buy_key", &[], &[("has_key", true)], 9),
        action("search_room", &[], &[("room_searched", true)], 2),
        action(
            "take_key",
            &[("room_searched", true)],
            &[("has_key", true)],
            1,
        ),
    ];
    let plan = planner
        .plan(
            &GoapWorldState::new(),
            &state(&[("has_key", true)]),
            &cheaper_actions,
        )
        .unwrap();
    assert_eq!(plan.actions, vec!["search_room", "take_key"]);
    assert_eq!(plan.total_cost, 3);

    let door_actions = vec![
        action(
            "break_door",
            &[("door_locked", true)],
            &[("door_open", true), ("door_locked", false)],
            5,
        ),
        action(
            "unlock_door",
            &[("has_key", true), ("door_locked", true)],
            &[("door_locked", false)],
            1,
        ),
        action(
            "open_door",
            &[("door_locked", false)],
            &[("door_open", true)],
            1,
        ),
    ];
    let start = state(&[("door_locked", true), ("has_key", true)]);
    let goal = state(&[("door_open", true), ("door_locked", false)]);
    let plan = planner.plan(&start, &goal, &door_actions).unwrap();
    assert_eq!(plan.actions, vec!["unlock_door", "open_door"]);
    assert_eq!(plan.total_cost, 2);
    assert_eq!(plan.states[1].get("door_locked"), Some(false));
    assert!(plan.states[1].is_true("has_key"));
    assert!(plan.states[2].is_true("door_open"));
    assert!(plan.states[2].satisfies(&goal));

    // Without the key, unlock cannot run and break_door is the only route.
    let locked_only = state(&[("door_locked", true)]);
    let plan = planner.plan(&locked_only, &goal, &door_actions).unwrap();
    assert_eq!(plan.actions, vec!["break_door"]);
    assert_eq!(plan.total_cost, 5);

    // A false precondition blocks an action when the fact is explicitly true.
    let blocked = vec![action(
        "open_door",
        &[("door_locked", false)],
        &[("door_open", true)],
        1,
    )];
    assert!(matches!(
        planner.plan(&locked_only, &state(&[("door_open", true)]), &blocked),
        Err(GoapError::Unreachable { expanded_states: 1 })
    ));
}

#[test]
fn goap_tie_breaks_deterministically_independent_of_action_order() {
    let planner = GoapPlanner::new(32);
    let start = GoapWorldState::new();
    let goal = state(&[("x", true)]);
    let alpha = action("alpha", &[], &[("x", true)], 1);
    let beta = action("beta", &[], &[("x", true)], 1);
    let variants = [
        vec![alpha.clone(), beta.clone()],
        vec![beta.clone(), alpha.clone()],
    ];
    let mut plans = Vec::new();
    for actions in variants {
        let first = planner.plan(&start, &goal, &actions).unwrap();
        let second = planner.plan(&start, &goal, &actions).unwrap();
        assert_eq!(first, second);
        plans.push(first);
    }
    assert_eq!(plans[0], plans[1]);
    assert_eq!(plans[0].actions, vec!["alpha"]);
    assert_eq!(plans[0].total_cost, 1);
}

#[test]
fn goap_detects_unreachable_goals_without_looping() {
    let planner = GoapPlanner::new(64);
    let start = GoapWorldState::new();

    // No action writes the goal fact at all.
    let impossible_goal = state(&[("flying", true)]);
    assert!(matches!(
        planner.plan(&start, &impossible_goal, &[]),
        Err(GoapError::Unreachable { expanded_states: 0 })
    ));

    // The goal fact is writable, but its precondition can never hold.
    let blocked_actions = vec![action("cast", &[("mana", true)], &[("flying", true)], 1)];
    assert!(matches!(
        planner.plan(&start, &impossible_goal, &blocked_actions),
        Err(GoapError::Unreachable { expanded_states: 1 })
    ));

    // Cyclic actions plus an ineffective action terminate deterministically.
    let loop_actions = vec![
        action("turn_on", &[("on", false)], &[("on", true)], 1),
        action("turn_off", &[("on", true)], &[("on", false)], 1),
        action("win", &[("never", true)], &[("flying", true)], 1),
    ];
    assert!(matches!(
        planner.plan(&start, &impossible_goal, &loop_actions),
        Err(GoapError::Unreachable { expanded_states: 2 })
    ));

    // Self-loop actions are pruned and never expand the finite state graph.
    let noop = action("wait", &[], &[], 1);
    let win = action("win", &[], &[("flying", true)], 10);
    let plan = planner
        .plan(&start, &impossible_goal, &[noop, win])
        .unwrap();
    assert_eq!(plan.actions, vec!["win"]);
    assert_eq!(plan.total_cost, 10);
    assert_eq!(plan.expanded_states, 1);
    assert_eq!(plan.visited_states, 2);
}

#[test]
fn goap_enforces_expansion_budget_and_validates_inputs() {
    let start = GoapWorldState::new();
    let goal = state(&[("flying", true)]);
    let actions = vec![
        action("turn_on", &[("on", false)], &[("on", true)], 1),
        action("turn_off", &[("on", true)], &[("on", false)], 1),
        action("win", &[("never", true)], &[("flying", true)], 1),
    ];
    let limited = GoapPlanner::new(1);
    assert!(matches!(
        limited.plan(&start, &goal, &actions),
        Err(GoapError::ExpansionLimitExceeded {
            expanded_states: 1,
            max_expansions: 1,
        })
    ));

    let zero_budget = GoapPlanner::new(0);
    assert!(matches!(
        zero_budget.plan(&start, &goal, &actions),
        Err(GoapError::InvalidConfig { .. })
    ));

    let planner = GoapPlanner::new(8);
    let zero_cost = vec![action("free", &[], &[("flying", true)], 0)];
    assert!(matches!(
        planner.plan(&start, &goal, &zero_cost),
        Err(GoapError::InvalidAction { .. })
    ));

    let duplicate = vec![
        action("dup", &[], &[("flying", true)], 1),
        action("dup", &[], &[("grounded", true)], 2),
    ];
    assert!(matches!(
        planner.plan(&start, &goal, &duplicate),
        Err(GoapError::InvalidAction { .. })
    ));

    let empty_name = vec![action("", &[], &[("flying", true)], 1)];
    assert!(matches!(
        planner.plan(&start, &goal, &empty_name),
        Err(GoapError::InvalidAction { .. })
    ));

    // Action input order cannot change validation or planning results.
    let reachable = vec![
        action("b_step", &[("a", true)], &[("goal", true)], 1),
        action("a_step", &[], &[("a", true)], 1),
    ];
    let mut reversed = reachable.clone();
    reversed.reverse();
    let plan_a = planner
        .plan(&start, &state(&[("goal", true)]), &reachable)
        .unwrap();
    let plan_b = planner
        .plan(&start, &state(&[("goal", true)]), &reversed)
        .unwrap();
    assert_eq!(plan_a, plan_b);
    assert_eq!(plan_a.actions, vec!["a_step", "b_step"]);
    assert_eq!(plan_a.total_cost, 2);
}
