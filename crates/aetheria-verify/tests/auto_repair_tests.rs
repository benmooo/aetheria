use aetheria_ecs::{Component, EntityId, World};
use aetheria_math::Tick;
use aetheria_sim::{InvariantViolation, Severity, TickPhase};
use aetheria_spec::{DiagnosticSeverity, InvariantDef};
use aetheria_verify::{
    AutoRepairConfig, AutoRepairEngine, AutoRepairReport, ClearanceIssue,
    DEFAULT_MAX_TOTAL_PROPOSALS, ReachabilityReport, RepairAction, RepairCheck, RepairProposal,
    SoftlockIssue, VerifiedRepair, VerifyError,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Health {
    hp_bp: i64,
    max_hp_bp: i64,
}

impl Component for Health {
    const NAME: &'static str = "combat.health";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Tags(Vec<String>);

impl Component for Tags {
    const NAME: &'static str = "core.tags";
}

fn violation(rule_id: &str, entities: Vec<EntityId>, detail: &str) -> InvariantViolation {
    InvariantViolation {
        rule_id: rule_id.to_string(),
        severity: Severity::Error,
        tick: Tick::ZERO,
        phase: TickPhase::InvariantCheck,
        entities,
        detail: detail.to_string(),
    }
}

fn field_range_def() -> InvariantDef {
    InvariantDef {
        id: "health_bounds".to_string(),
        kind: "field_range".to_string(),
        severity: DiagnosticSeverity::Error,
        max_depth: None,
        components: None,
        component: Some("combat.health".to_string()),
        field: Some("hp_bp".to_string()),
        min: Some(0),
        max: None,
        max_field: Some("max_hp_bp".to_string()),
        max_us: None,
    }
}

fn entity_cap_def() -> InvariantDef {
    InvariantDef {
        id: "entity_cap".to_string(),
        kind: "entity_cap".to_string(),
        severity: DiagnosticSeverity::Error,
        max_depth: None,
        components: None,
        component: None,
        field: None,
        min: None,
        max: None,
        max_field: None,
        max_us: None,
    }
}

fn reachability_report(reachable: bool) -> ReachabilityReport {
    if reachable {
        return ReachabilityReport {
            reachable: true,
            solution_path: vec![0, 1],
            unreached_targets: Vec::new(),
            softlocks: Vec::new(),
            clearance_issues: Vec::new(),
            expanded_states: 4,
            region_count: 2,
        };
    }
    ReachabilityReport {
        reachable: false,
        solution_path: Vec::new(),
        unreached_targets: vec!["objective_a".to_string(), "exit".to_string()],
        softlocks: vec![
            SoftlockIssue {
                region_id: 2,
                kind: "unreachable_exit".to_string(),
                detail: "exit room sealed".to_string(),
            },
            SoftlockIssue {
                region_id: 3,
                kind: "self_locking_key".to_string(),
                detail: "key is behind its own door".to_string(),
            },
        ],
        clearance_issues: vec![ClearanceIssue {
            x: 4,
            y: 5,
            measured_width: 4.0,
            required_width: 8.0,
            detail: "corridor too narrow".to_string(),
        }],
        expanded_states: 12,
        region_count: 5,
    }
}

fn simple_proposal(id: &str, rule_id: &str, cost: u32) -> RepairProposal {
    RepairProposal {
        id: id.to_string(),
        rule_id: rule_id.to_string(),
        action: RepairAction::Custom {
            kind: "test_action".to_string(),
            payload: json!({"id": id}),
        },
        description: format!("test proposal {id}"),
        estimated_cost: cost,
    }
}

#[test]
fn field_range_generates_clamps_and_real_patch_resolves() {
    let mut world = World::new();
    world.register::<Health>();
    let over = world.spawn().expect("spawn over");
    let under = world.spawn().expect("spawn under");
    world
        .insert(
            over,
            Health {
                hp_bp: 150,
                max_hp_bp: 100,
            },
        )
        .expect("insert over");
    world
        .insert(
            under,
            Health {
                hp_bp: -5,
                max_hp_bp: 100,
            },
        )
        .expect("insert under");

    let def = field_range_def();
    let v_over = violation("health_bounds", vec![over], "hp above max_hp_bp");
    let v_under = violation("health_bounds", vec![under], "hp below min");
    let engine = AutoRepairEngine::new(AutoRepairConfig::default()).expect("engine");

    let proposals = engine.propose_for_world(
        &world,
        std::slice::from_ref(&def),
        &[v_over.clone(), v_under.clone()],
    );
    assert_eq!(proposals.len(), 2);
    let over_prop = proposals
        .iter()
        .find(|p| matches!(p.action, RepairAction::PatchComponent { entity, .. } if entity == over))
        .expect("over proposal");
    assert_eq!(over_prop.rule_id, "health_bounds");
    assert_eq!(over_prop.estimated_cost, 1);
    assert!(!over_prop.description.is_empty());
    assert_eq!(
        over_prop.action,
        RepairAction::PatchComponent {
            entity: over,
            component: "combat.health".to_string(),
            patch: json!({"hp_bp": 100}),
        }
    );
    let under_prop = proposals
        .iter()
        .find(
            |p| matches!(p.action, RepairAction::PatchComponent { entity, .. } if entity == under),
        )
        .expect("under proposal");
    assert_eq!(
        under_prop.action,
        RepairAction::PatchComponent {
            entity: under,
            component: "combat.health".to_string(),
            patch: json!({"hp_bp": 0}),
        }
    );

    // Reordering the violations does not change deterministic proposals.
    let reversed = engine.propose_for_world(&world, &[def], &[v_under.clone(), v_over.clone()]);
    assert_eq!(proposals, reversed);

    let snapshot = world.snapshot().expect("snapshot");
    let mut patched_count = 0usize;
    let report = engine
        .run(proposals.clone(), &[v_over, v_under], None, |proposal| {
            let RepairAction::PatchComponent {
                entity,
                component,
                patch,
            } = &proposal.action
            else {
                return Ok(RepairCheck {
                    resolved: false,
                    remaining_violations: Vec::new(),
                    reachability_ok: None,
                });
            };
            world
                .patch_component(*entity, component, patch)
                .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?;
            patched_count += 1;
            let value = world
                .get_component_json(*entity, component)
                .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?
                .expect("patched component json");
            let hp = value
                .get("hp_bp")
                .and_then(Value::as_i64)
                .expect("hp_bp after patch");
            assert!((0..=100).contains(&hp), "patched hp {hp} within range");
            world
                .restore(&snapshot)
                .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?;
            Ok(RepairCheck {
                resolved: true,
                remaining_violations: Vec::new(),
                reachability_ok: None,
            })
        })
        .expect("run repair");

    assert_eq!(patched_count, 2);
    assert_eq!(report.proposals_tested, 2);
    assert_eq!(report.passing.len(), 2);
    assert_eq!(report.failed_count, 0);
    assert_eq!(report.unresolved_issues, 0);
    let selected = report.selected.expect("selected");
    assert!(selected.preflight_passed);
    assert_eq!(
        selected.proposal, proposals[0],
        "tie-break selects lexicographically lowest id"
    );
    // Dry-run restored the world to its pre-repair state.
    let restored = world
        .get_component_json(over, "combat.health")
        .expect("json")
        .expect("component");
    assert_eq!(restored.get("hp_bp").and_then(Value::as_i64), Some(150));
}

#[test]
fn entity_cap_skips_players_and_respects_bounds() {
    let mut world = World::new();
    world.register::<Tags>();
    let player = world.spawn().expect("player");
    let enemy_a = world.spawn().expect("enemy_a");
    let enemy_b = world.spawn().expect("enemy_b");
    world
        .insert(player, Tags(vec!["player".to_string()]))
        .expect("tag player");
    world
        .insert(enemy_a, Tags(vec!["enemy".to_string()]))
        .expect("tag enemy_a");
    world
        .insert(enemy_b, Tags(vec!["enemy".to_string()]))
        .expect("tag enemy_b");

    let def = entity_cap_def();
    let v = violation(
        "entity_cap",
        vec![player, enemy_a, enemy_b],
        "too many entities",
    );
    let engine = AutoRepairEngine::new(AutoRepairConfig::default()).expect("engine");
    let proposals =
        engine.propose_for_world(&world, std::slice::from_ref(&def), std::slice::from_ref(&v));
    assert_eq!(proposals.len(), 2);
    let despawned: Vec<EntityId> = proposals
        .iter()
        .filter_map(|p| match p.action {
            RepairAction::DespawnEntity { entity } => Some(entity),
            _ => None,
        })
        .collect();
    assert_eq!(despawned, vec![enemy_a, enemy_b]);
    assert!(proposals.iter().all(|p| p.estimated_cost == 2));
    assert!(!despawned.contains(&player));

    // With no explicit entities, the highest non-player EntityId is selected deterministically.
    let narrow = AutoRepairEngine::new(AutoRepairConfig {
        max_proposals_per_issue: 1,
        max_total_proposals: 8,
    })
    .expect("narrow engine");
    let empty = violation("entity_cap", Vec::new(), "entity cap exceeded");
    let narrow_props = narrow.propose_for_world(&world, &[def], &[empty]);
    assert_eq!(narrow_props.len(), 1);
    assert_eq!(
        narrow_props[0].action,
        RepairAction::DespawnEntity { entity: enemy_b }
    );

    let snapshot = world.snapshot().expect("snapshot");
    let report = narrow
        .run(
            narrow_props.clone(),
            &[violation("entity_cap", Vec::new(), "cap")],
            None,
            |p| {
                let RepairAction::DespawnEntity { entity } = p.action else {
                    return Ok(RepairCheck {
                        resolved: false,
                        remaining_violations: Vec::new(),
                        reachability_ok: None,
                    });
                };
                world
                    .despawn(entity)
                    .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?;
                assert!(!world.is_alive(entity));
                world
                    .restore(&snapshot)
                    .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?;
                Ok(RepairCheck {
                    resolved: true,
                    remaining_violations: Vec::new(),
                    reachability_ok: None,
                })
            },
        )
        .expect("run despawn");
    assert_eq!(report.selected.expect("selected").proposal, narrow_props[0]);
    assert_eq!(report.unresolved_issues, 0);
}

#[test]
fn proposal_generation_is_bounded_deduplicated_and_deterministic() {
    let mut world = World::new();
    world.register::<Health>();
    let entities: Vec<EntityId> = (0..5)
        .map(|_| {
            let e = world.spawn().expect("spawn");
            world
                .insert(
                    e,
                    Health {
                        hp_bp: 500,
                        max_hp_bp: 100,
                    },
                )
                .expect("insert");
            e
        })
        .collect();

    let mut def = field_range_def();
    def.max = Some(100);
    def.max_field = None;
    let violations: Vec<InvariantViolation> = entities
        .iter()
        .map(|&e| violation("health_bounds", vec![e], "hp over max"))
        .collect();

    let capped = AutoRepairEngine::new(AutoRepairConfig {
        max_proposals_per_issue: 2,
        max_total_proposals: 3,
    })
    .expect("capped engine");
    let props = capped.propose_for_world(&world, std::slice::from_ref(&def), &violations);
    assert_eq!(props.len(), 3, "total proposal cap enforced");
    let again = capped.propose_for_world(&world, &[def.clone()], &violations);
    assert_eq!(props, again, "repeat generation is identical");

    // Exact duplicate violations collapse to one canonical action proposal.
    let mut max_pen_def = entity_cap_def();
    max_pen_def.id = "no_wall_tunneling".to_string();
    max_pen_def.kind = "max_penetration".to_string();
    let max_pen_def = InvariantDef {
        max_depth: Some(0.5),
        ..max_pen_def
    };
    let dup_v = violation("no_wall_tunneling", vec![entities[0]], "deep wall clip");
    let custom_props = AutoRepairEngine::default().propose_for_world(
        &world,
        std::slice::from_ref(&max_pen_def),
        &[dup_v.clone(), dup_v],
    );
    assert_eq!(custom_props.len(), 1);
    assert_eq!(custom_props[0].rule_id, "no_wall_tunneling");
    assert_eq!(custom_props[0].estimated_cost, 2);
    match &custom_props[0].action {
        RepairAction::Custom { kind, payload } => {
            assert_eq!(kind, "max_penetration_mitigation");
            assert_eq!(payload["rule_id"], "no_wall_tunneling");
            assert_eq!(payload["entities"].as_array().map(Vec::len), Some(1));
        }
        other => panic!("expected custom mitigation, got {other:?}"),
    }

    // Unknown rules still produce one deterministic custom mitigation.
    let unknown_v = violation("mystery_rule", vec![entities[0]], "unknown");
    let unknown_props = AutoRepairEngine::default().propose_for_world(&world, &[def], &[unknown_v]);
    assert_eq!(unknown_props.len(), 1);
    assert!(matches!(
        &unknown_props[0].action,
        RepairAction::Custom { kind, .. } if kind == "unknown_mitigation"
    ));

    // Invalid configurations fail closed with ERR_INVALID_ARGS.
    let bad = AutoRepairEngine::new(AutoRepairConfig {
        max_proposals_per_issue: 0,
        max_total_proposals: 4,
    })
    .expect_err("zero per issue rejected");
    assert_eq!(bad.code(), "ERR_INVALID_ARGS");
    let bad_total = AutoRepairEngine::new(AutoRepairConfig {
        max_proposals_per_issue: 1,
        max_total_proposals: 0,
    })
    .expect_err("zero total rejected");
    assert_eq!(bad_total.code(), "ERR_INVALID_ARGS");
    let config = AutoRepairConfig::default();
    assert_eq!(config.max_proposals_per_issue, 2);
    assert_eq!(config.max_total_proposals, DEFAULT_MAX_TOTAL_PROPOSALS);
    assert_eq!(
        AutoRepairEngine::new(config.clone())
            .expect("valid")
            .config(),
        &config
    );
}

#[test]
fn reachability_proposals_and_run_track_reachability() {
    let report = reachability_report(false);
    let engine = AutoRepairEngine::default();
    let proposals = engine.propose_for_reachability(&report, "level_dungeon");
    assert!(!proposals.is_empty());
    // 2 softlocks + 1 clearance + 2 targets
    assert_eq!(proposals.len(), 5);
    let kinds: std::collections::BTreeSet<String> = proposals
        .iter()
        .filter_map(|p| match &p.action {
            RepairAction::Custom { kind, payload } => {
                assert_eq!(payload["level_id"], "level_dungeon");
                Some(kind.clone())
            }
            _ => None,
        })
        .collect();
    assert!(kinds.contains("rewrite_reachability_unlock"));
    assert!(kinds.contains("widen_clearance"));
    assert!(kinds.contains("unblock_exit"));
    assert_eq!(
        proposals,
        engine.propose_for_reachability(&report, "level_dungeon")
    );
    assert!(
        proposals
            .iter()
            .all(|p| p.estimated_cost == 2 || p.estimated_cost == 3)
    );

    let bounded = AutoRepairEngine::new(AutoRepairConfig {
        max_proposals_per_issue: 2,
        max_total_proposals: 2,
    })
    .expect("bounded engine")
    .propose_for_reachability(&report, "level_dungeon");
    assert_eq!(bounded.len(), 2);

    let reachable = reachability_report(true);
    assert!(
        engine
            .propose_for_reachability(&reachable, "level_dungeon")
            .is_empty()
    );

    // A generic recovery proposal is emitted for an unreachable report with no listed issues.
    let bare = ReachabilityReport {
        reachable: false,
        ..reachability_report(false)
    };
    let bare = ReachabilityReport {
        unreached_targets: Vec::new(),
        softlocks: Vec::new(),
        clearance_issues: Vec::new(),
        ..bare
    };
    let bare_props = engine.propose_for_reachability(&bare, "level_bare");
    assert_eq!(bare_props.len(), 1);
    assert!(matches!(
        &bare_props[0].action,
        RepairAction::Custom { kind, payload }
            if kind == "rewrite_reachability_unlock" && payload["level_id"] == "level_bare"
    ));

    let run_report = engine
        .run(proposals, &[], Some(&report), |p| {
            assert!(matches!(p.action, RepairAction::Custom { .. }));
            Ok(RepairCheck {
                resolved: true,
                remaining_violations: Vec::new(),
                reachability_ok: Some(true),
            })
        })
        .expect("reachability run");
    assert_eq!(run_report.issues_considered, 1);
    assert_eq!(run_report.reachability_before, Some(false));
    assert_eq!(run_report.reachability_after, Some(true));
    assert_eq!(run_report.unresolved_issues, 0);
    assert!(run_report.selected.is_some());

    // No proposals for unreachable report leaves the reachability issue unresolved.
    let unresolved = engine
        .run(Vec::new(), &[], Some(&report), |_| {
            panic!("evaluator must not run with no proposals")
        })
        .expect("empty run");
    assert_eq!(unresolved.proposals_generated, 0);
    assert_eq!(unresolved.proposals_tested, 0);
    assert!(unresolved.selected.is_none());
    assert_eq!(unresolved.issues_considered, 1);
    assert_eq!(unresolved.unresolved_issues, 1);
    assert_eq!(unresolved.reachability_before, Some(false));
    assert_eq!(unresolved.reachability_after, Some(false));

    // Reachable report with no violations and no proposals is already clear.
    let clear = engine
        .run(Vec::new(), &[], Some(&reachable), |_| {
            panic!("evaluator must not run with no proposals")
        })
        .expect("clear run");
    assert_eq!(clear.issues_considered, 0);
    assert_eq!(clear.unresolved_issues, 0);
    assert_eq!(clear.reachability_before, Some(true));
    assert_eq!(clear.reachability_after, Some(true));
    assert!(clear.selected.is_none());
}

#[test]
fn run_ranks_minimal_cost_deterministically_and_counts_failures() {
    let engine = AutoRepairEngine::new(AutoRepairConfig {
        max_proposals_per_issue: 2,
        max_total_proposals: 8,
    })
    .expect("engine");
    let proposals = vec![
        simple_proposal("z_expensive", "rule_b", 3),
        simple_proposal("b_fails", "rule_a", 1),
        simple_proposal("c_tie", "rule_a", 1),
        simple_proposal("a_tie", "rule_a", 1),
    ];
    let originals = vec![
        violation("rule_a", Vec::new(), "first"),
        violation("rule_b", Vec::new(), "second"),
    ];

    let evaluator_failure = violation("rule_a", Vec::new(), "still broken");
    let run_once = |input: Vec<RepairProposal>| {
        engine.run(input, &originals, None, |p| {
            if p.id == "b_fails" {
                Ok(RepairCheck {
                    resolved: false,
                    remaining_violations: vec![evaluator_failure.clone()],
                    reachability_ok: None,
                })
            } else {
                Ok(RepairCheck {
                    resolved: true,
                    remaining_violations: Vec::new(),
                    reachability_ok: None,
                })
            }
        })
    };
    let report = run_once(proposals.clone()).expect("run");
    assert_eq!(report.issues_considered, 2);
    assert_eq!(report.proposals_generated, 4);
    assert_eq!(report.proposals_tested, 4);
    assert_eq!(report.failed_count, 1);
    let passing_ids: Vec<&str> = report
        .passing
        .iter()
        .map(|v| v.proposal.id.as_str())
        .collect();
    assert_eq!(passing_ids, vec!["a_tie", "c_tie", "z_expensive"]);
    assert!(report.passing.iter().all(|v| v.preflight_passed));
    let selected = report.selected.as_ref().expect("selected");
    assert_eq!(selected.proposal.id, "a_tie");
    assert_eq!(selected.proposal.estimated_cost, 1);
    assert_eq!(report.unresolved_issues, 0);

    // Input order does not affect the report.
    let mut reversed = proposals;
    reversed.reverse();
    let report_again = run_once(reversed).expect("run reversed");
    assert_eq!(report, report_again);

    // Truncation evaluates only the lowest-cost proposals.
    let truncating = AutoRepairEngine::new(AutoRepairConfig {
        max_proposals_per_issue: 2,
        max_total_proposals: 2,
    })
    .expect("truncating engine");
    let many = vec![
        simple_proposal("cost5", "r", 5),
        simple_proposal("cost1", "r", 1),
        simple_proposal("cost3", "r", 3),
        simple_proposal("cost2", "r", 2),
    ];
    let mut seen = Vec::new();
    let truncated = truncating
        .run(many, &[], None, |p| {
            seen.push(p.id.clone());
            Ok(RepairCheck {
                resolved: true,
                remaining_violations: Vec::new(),
                reachability_ok: None,
            })
        })
        .expect("truncated run");
    assert_eq!(seen, vec!["cost1", "cost2"]);
    assert_eq!(truncated.proposals_generated, 4);
    assert_eq!(truncated.proposals_tested, 2);
    assert_eq!(truncated.passing.len(), 2);
    assert_eq!(truncated.selected.expect("selected").proposal.id, "cost1");

    // Evaluator errors propagate unchanged.
    let err = engine
        .run(vec![simple_proposal("only", "r", 1)], &[], None, |_| {
            Err(VerifyError::InvalidArgs("evaluator failed".to_string()))
        })
        .expect_err("evaluator error propagates");
    assert_eq!(
        err,
        VerifyError::InvalidArgs("evaluator failed".to_string())
    );
}

#[test]
fn unresolved_issue_accounting_and_preflight_rules() {
    let warning = InvariantViolation {
        severity: Severity::Warn,
        ..violation("rule_warn", Vec::new(), "non-blocking warning")
    };
    let error = violation("rule_err", Vec::new(), "blocking error");

    assert!(
        RepairCheck {
            resolved: true,
            remaining_violations: vec![warning.clone()],
            reachability_ok: None,
        }
        .all_clear()
    );
    assert!(
        RepairCheck {
            resolved: true,
            remaining_violations: vec![warning],
            reachability_ok: Some(true),
        }
        .all_clear()
    );
    assert!(
        !RepairCheck {
            resolved: true,
            remaining_violations: vec![error.clone()],
            reachability_ok: None,
        }
        .all_clear()
    );
    assert!(
        !RepairCheck {
            resolved: false,
            remaining_violations: Vec::new(),
            reachability_ok: None,
        }
        .all_clear()
    );
    assert!(
        !RepairCheck {
            resolved: true,
            remaining_violations: Vec::new(),
            reachability_ok: Some(false),
        }
        .all_clear()
    );

    let engine = AutoRepairEngine::default();
    let report = engine
        .run(
            vec![simple_proposal("partial", "rule_err", 1)],
            &[
                violation("rule_err", Vec::new(), "one"),
                violation("rule_err", Vec::new(), "two"),
            ],
            None,
            |_| {
                Ok(RepairCheck {
                    resolved: true,
                    remaining_violations: vec![error.clone()],
                    reachability_ok: None,
                })
            },
        )
        .expect("partial run");
    assert_eq!(report.issues_considered, 2);
    assert!(report.passing.is_empty());
    assert_eq!(report.failed_count, 1);
    assert!(report.selected.is_none());
    assert_eq!(report.unresolved_issues, 2);

    // Reachability stays unresolved when the selected check does not assert reachability_ok.
    let unreachable = reachability_report(false);
    let reach_report = engine
        .run(
            vec![simple_proposal("fix_invariants", "rule", 1)],
            &[],
            Some(&unreachable),
            |_| {
                Ok(RepairCheck {
                    resolved: true,
                    remaining_violations: Vec::new(),
                    reachability_ok: None,
                })
            },
        )
        .expect("reachability unresolved run");
    assert!(reach_report.selected.is_some());
    assert_eq!(reach_report.reachability_before, Some(false));
    assert_eq!(reach_report.reachability_after, Some(false));
    assert_eq!(reach_report.unresolved_issues, 1);
}

#[test]
fn serde_and_json_schema_roundtrip() {
    let proposal = RepairProposal {
        id: "health_bounds:patch:e0@1:combat.health.hp_bp:100".to_string(),
        rule_id: "health_bounds".to_string(),
        action: RepairAction::PatchComponent {
            entity: EntityId::new(0, 1),
            component: "combat.health".to_string(),
            patch: json!({"hp_bp": 100}),
        },
        description: "clamp hp".to_string(),
        estimated_cost: 1,
    };
    let encoded = serde_json::to_string(&proposal).expect("encode proposal");
    let decoded: RepairProposal = serde_json::from_str(&encoded).expect("decode proposal");
    assert_eq!(proposal, decoded);

    let check = RepairCheck {
        resolved: true,
        remaining_violations: Vec::new(),
        reachability_ok: Some(true),
    };
    let verified = VerifiedRepair {
        proposal: proposal.clone(),
        dry_run: check.clone(),
        preflight_passed: true,
    };
    let report = AutoRepairReport {
        issues_considered: 1,
        proposals_generated: 1,
        proposals_tested: 1,
        passing: vec![verified.clone()],
        failed_count: 0,
        selected: Some(verified),
        unresolved_issues: 0,
        reachability_before: Some(false),
        reachability_after: Some(true),
    };
    for value in [
        serde_json::to_value(&check).expect("check value"),
        serde_json::to_value(&report).expect("report value"),
        serde_json::to_value(AutoRepairConfig::default()).expect("config value"),
    ] {
        assert!(value.is_object());
    }
    let report_json = serde_json::to_string(&report).expect("encode report");
    let decoded_report: AutoRepairReport =
        serde_json::from_str(&report_json).expect("decode report");
    assert_eq!(report, decoded_report);

    let config = AutoRepairConfig {
        max_proposals_per_issue: 3,
        max_total_proposals: 9,
    };
    let config_json = serde_json::to_string(&config).expect("encode config");
    let decoded_config: AutoRepairConfig =
        serde_json::from_str(&config_json).expect("decode config");
    assert_eq!(config, decoded_config);

    let proposal_schema =
        serde_json::to_value(schemars::schema_for!(RepairProposal)).expect("proposal schema");
    let report_schema =
        serde_json::to_value(schemars::schema_for!(AutoRepairReport)).expect("report schema");
    let config_schema =
        serde_json::to_value(schemars::schema_for!(AutoRepairConfig)).expect("config schema");
    assert!(proposal_schema.is_object());
    assert!(report_schema.is_object());
    assert!(config_schema.is_object());
    assert!(proposal_schema.to_string().contains("RepairProposal"));
    assert!(report_schema.to_string().contains("AutoRepairReport"));
}
