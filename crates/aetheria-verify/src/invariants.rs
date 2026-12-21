//! Runtime invariant engine supporting Rust `InvariantRule`s and declarative
//! `invariants/*.toml` rules (`ADR-0006` §2).

use crate::error::VerifyError;
use aetheria_ecs::{EntityId, World};
use aetheria_math::Tick;
use aetheria_sim::{InvariantViolation, Severity, TickPhase};
use aetheria_spec::{DiagnosticSeverity, InvariantDef};
use serde_json::Value;

/// Read-only snapshot context passed to every [`InvariantRule`] during `InvariantCheck`.
pub struct InvariantCtx<'a> {
    /// Current simulation tick.
    pub tick: Tick,
    /// Read-only reference to the live ECS world.
    pub world: &'a World,
    /// Deepest solid contact penetration observed this tick.
    pub max_penetration_depth: f32,
    /// Measured tick duration in microseconds (telemetry/perf gate only).
    pub tick_duration_us: u64,
    /// Configured entity cap.
    pub entity_cap: u32,
}

/// Execution mode controlling whether evaluation halts on first error/fatal violation.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum InvariantMode {
    /// Stops evaluating further rules after the first `Error` or `Fatal` violation.
    FailFast,
    /// Evaluates every rule and collects all violations.
    CollectAll,
}

/// Read-only invariant rule contract (ADR-0006 §2).
pub trait InvariantRule: Send + Sync {
    /// Stable rule identifier (e.g., `"no_wall_tunneling"`).
    fn id(&self) -> &str;

    /// Severity emitted when this rule fails.
    fn severity(&self) -> Severity;

    /// Checks the rule against `ctx` without mutating simulation state.
    fn check(&self, ctx: &InvariantCtx<'_>) -> Vec<InvariantViolation>;
}

/// Converts a spec [`DiagnosticSeverity`] to a simulation [`Severity`].
#[must_use]
pub const fn map_severity(severity: DiagnosticSeverity) -> Severity {
    match severity {
        DiagnosticSeverity::Info => Severity::Info,
        DiagnosticSeverity::Warn => Severity::Warn,
        DiagnosticSeverity::Error => Severity::Error,
        DiagnosticSeverity::Fatal => Severity::Fatal,
    }
}

/// Ordered collection of [`InvariantRule`]s evaluated during `TickPhase::InvariantCheck`.
#[derive(Default)]
pub struct InvariantSuite {
    rules: Vec<Box<dyn InvariantRule>>,
}

impl InvariantSuite {
    /// Creates an empty [`InvariantSuite`].
    #[must_use]
    pub fn new() -> Self {
        Self { rules: Vec::new() }
    }

    /// Registers a custom [`InvariantRule`].
    pub fn add_rule(&mut self, rule: Box<dyn InvariantRule>) {
        self.rules.push(rule);
    }

    /// Returns the number of registered rules.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// Returns `true` when no rules are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Compiles declarative `invariants/*.toml` definitions into runtime rules.
    pub fn from_defs(defs: &[InvariantDef]) -> Result<Self, VerifyError> {
        let mut suite = Self::new();
        for def in defs {
            let severity = map_severity(def.severity);
            match def.kind.as_str() {
                "max_penetration" => {
                    let max_depth = def.max_depth.ok_or_else(|| {
                        VerifyError::InvalidArgs(format!(
                            "invariant `{}` missing max_depth",
                            def.id
                        ))
                    })?;
                    suite.add_rule(Box::new(MaxPenetrationRule {
                        id: def.id.clone(),
                        severity,
                        max_depth,
                    }));
                }
                "finite_components" => {
                    let components = def.components.clone().unwrap_or_default();
                    suite.add_rule(Box::new(FiniteComponentsRule {
                        id: def.id.clone(),
                        severity,
                        components,
                    }));
                }
                "field_range" => {
                    let component = def.component.clone().ok_or_else(|| {
                        VerifyError::InvalidArgs(format!(
                            "invariant `{}` missing component",
                            def.id
                        ))
                    })?;
                    let field = def.field.clone().ok_or_else(|| {
                        VerifyError::InvalidArgs(format!("invariant `{}` missing field", def.id))
                    })?;
                    suite.add_rule(Box::new(FieldRangeRule {
                        id: def.id.clone(),
                        severity,
                        component,
                        field,
                        min: def.min,
                        max: def.max,
                        max_field: def.max_field.clone(),
                    }));
                }
                "tick_duration_max" => {
                    let max_us = def.max_us.ok_or_else(|| {
                        VerifyError::InvalidArgs(format!("invariant `{}` missing max_us", def.id))
                    })?;
                    suite.add_rule(Box::new(TickDurationMaxRule {
                        id: def.id.clone(),
                        severity,
                        max_us,
                    }));
                }
                "entity_cap" => {
                    suite.add_rule(Box::new(EntityCapRule {
                        id: def.id.clone(),
                        severity,
                    }));
                }
                other => {
                    // Other spec-declared kinds (monotonic_cooldowns, no_orphan_projectiles,
                    // bounds_check) are evaluated by blueprint hooks or custom rules.
                    let _ = other;
                }
            }
        }
        Ok(suite)
    }

    /// Evaluates registered rules against `ctx` using the requested [`InvariantMode`].
    #[must_use]
    pub fn evaluate(&self, ctx: &InvariantCtx<'_>, mode: InvariantMode) -> Vec<InvariantViolation> {
        let mut all = Vec::new();
        for rule in &self.rules {
            let mut found = rule.check(ctx);
            if found.is_empty() {
                continue;
            }
            let has_blocking = found
                .iter()
                .any(|v| matches!(v.severity, Severity::Error | Severity::Fatal));
            if mode == InvariantMode::FailFast && has_blocking {
                all.push(found.remove(0));
                break;
            }
            all.extend(found);
        }
        all
    }
}

/// Enforces `max_penetration_depth <= max_depth`.
pub struct MaxPenetrationRule {
    /// Rule ID.
    pub id: String,
    /// Severity.
    pub severity: Severity,
    /// Maximum allowed penetration depth in world units.
    pub max_depth: f32,
}

impl InvariantRule for MaxPenetrationRule {
    fn id(&self) -> &str {
        &self.id
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn check(&self, ctx: &InvariantCtx<'_>) -> Vec<InvariantViolation> {
        if !ctx.max_penetration_depth.is_finite() || ctx.max_penetration_depth > self.max_depth {
            return vec![InvariantViolation {
                rule_id: self.id.clone(),
                severity: self.severity,
                tick: ctx.tick,
                phase: TickPhase::InvariantCheck,
                entities: Vec::new(),
                detail: format!(
                    "penetration depth {} exceeds max_depth {}",
                    ctx.max_penetration_depth, self.max_depth
                ),
            }];
        }
        Vec::new()
    }
}

/// Enforces all numeric fields of listed components are finite (`!NaN`, `!Inf`).
pub struct FiniteComponentsRule {
    /// Rule ID.
    pub id: String,
    /// Severity.
    pub severity: Severity,
    /// Canonical component names to inspect.
    pub components: Vec<String>,
}

impl InvariantRule for FiniteComponentsRule {
    fn id(&self) -> &str {
        &self.id
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn check(&self, ctx: &InvariantCtx<'_>) -> Vec<InvariantViolation> {
        let mut violations = Vec::new();
        for entity in ctx.world.alive_entities() {
            for comp_name in &self.components {
                let Ok(Some(val)) = ctx.world.get_component_json(entity, comp_name) else {
                    continue;
                };
                if let Some(bad_path) = find_non_finite_path(&val, "") {
                    violations.push(InvariantViolation {
                        rule_id: self.id.clone(),
                        severity: self.severity,
                        tick: ctx.tick,
                        phase: TickPhase::InvariantCheck,
                        entities: vec![entity],
                        detail: format!("non-finite float in `{comp_name}`.{bad_path}"),
                    });
                }
            }
        }
        violations
    }
}

fn find_non_finite_path(val: &Value, path: &str) -> Option<String> {
    match val {
        Value::Number(n) => {
            if let Some(f) = n.as_f64()
                && !f.is_finite()
            {
                return Some(path.to_string());
            }
            None
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                if let Some(p) = find_non_finite_path(item, &format!("{path}[{i}]")) {
                    return Some(p);
                }
            }
            None
        }
        Value::Object(map) => {
            for (k, v) in map {
                let child = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                if let Some(p) = find_non_finite_path(v, &child) {
                    return Some(p);
                }
            }
            None
        }
        Value::Null | Value::Bool(_) | Value::String(_) => None,
    }
}

/// Enforces integer field bounds `[min, max]` or `[min, sibling_max_field]` across all entities.
pub struct FieldRangeRule {
    /// Rule ID.
    pub id: String,
    /// Severity.
    pub severity: Severity,
    /// Canonical component name.
    pub component: String,
    /// Field name within `component`.
    pub field: String,
    /// Optional inclusive minimum.
    pub min: Option<i64>,
    /// Optional inclusive constant maximum.
    pub max: Option<i64>,
    /// Optional sibling field acting as inclusive upper bound.
    pub max_field: Option<String>,
}

impl InvariantRule for FieldRangeRule {
    fn id(&self) -> &str {
        &self.id
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn check(&self, ctx: &InvariantCtx<'_>) -> Vec<InvariantViolation> {
        let mut violations = Vec::new();
        for entity in ctx.world.alive_entities() {
            let Ok(Some(val)) = ctx.world.get_component_json(entity, &self.component) else {
                continue;
            };
            let Some(obj) = val.as_object() else {
                continue;
            };
            let Some(raw) = obj.get(&self.field).and_then(Value::as_i64) else {
                continue;
            };
            if let Some(min) = self.min
                && raw < min
            {
                violations.push(self.make_violation(
                    ctx.tick,
                    entity,
                    format!("{}.{} = {raw} < min {min}", self.component, self.field),
                ));
            }
            if let Some(max) = self.max
                && raw > max
            {
                violations.push(self.make_violation(
                    ctx.tick,
                    entity,
                    format!("{}.{} = {raw} > max {max}", self.component, self.field),
                ));
            }
            if let Some(ref mf) = self.max_field
                && let Some(max_val) = obj.get(mf).and_then(Value::as_i64)
                && raw > max_val
            {
                violations.push(self.make_violation(
                    ctx.tick,
                    entity,
                    format!(
                        "{}.{} = {raw} > {mf} ({max_val})",
                        self.component, self.field
                    ),
                ));
            }
        }
        violations
    }
}

impl FieldRangeRule {
    fn make_violation(&self, tick: Tick, entity: EntityId, detail: String) -> InvariantViolation {
        InvariantViolation {
            rule_id: self.id.clone(),
            severity: self.severity,
            tick,
            phase: TickPhase::InvariantCheck,
            entities: vec![entity],
            detail,
        }
    }
}

/// Enforces `tick_duration_us <= max_us`.
pub struct TickDurationMaxRule {
    /// Rule ID.
    pub id: String,
    /// Severity.
    pub severity: Severity,
    /// Maximum allowed tick duration in microseconds.
    pub max_us: u64,
}

impl InvariantRule for TickDurationMaxRule {
    fn id(&self) -> &str {
        &self.id
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn check(&self, ctx: &InvariantCtx<'_>) -> Vec<InvariantViolation> {
        if ctx.tick_duration_us > self.max_us {
            return vec![InvariantViolation {
                rule_id: self.id.clone(),
                severity: self.severity,
                tick: ctx.tick,
                phase: TickPhase::InvariantCheck,
                entities: Vec::new(),
                detail: format!(
                    "tick duration {}us exceeds budget {}us",
                    ctx.tick_duration_us, self.max_us
                ),
            }];
        }
        Vec::new()
    }
}

/// Enforces live entity count does not exceed configured `entity_cap`.
pub struct EntityCapRule {
    /// Rule ID.
    pub id: String,
    /// Severity.
    pub severity: Severity,
}

impl InvariantRule for EntityCapRule {
    fn id(&self) -> &str {
        &self.id
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn check(&self, ctx: &InvariantCtx<'_>) -> Vec<InvariantViolation> {
        let count = ctx.world.entity_count();
        if count > ctx.entity_cap {
            return vec![InvariantViolation {
                rule_id: self.id.clone(),
                severity: self.severity,
                tick: ctx.tick,
                phase: TickPhase::InvariantCheck,
                entities: Vec::new(),
                detail: format!("entity count {count} exceeds cap {}", ctx.entity_cap),
            }];
        }
        Vec::new()
    }
}
