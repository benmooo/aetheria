;; Skybound Platformer — Tier-2 moving platform & hazard oscillation script
;; Targets the `aetheria:sim@0.2.0` (`aetheria_host`) linear-memory ABI
;; defined in `crates/aetheria-script/src/wasmtime_host.rs` and
;; `crates/aetheria-script/wit/aetheria-sim-v02.wit`.
;;
;; Deterministic behavior:
;; - On level load, emits a `platform_system_ready` event and resets UI telemetry.
;; - Each tick, queries entities tagged `"platform"` and alternates horizontal
;;   patrol impulses across a 120-tick ping-pong cycle (2.0 s @ 60 Hz).
;; - Every 60 ticks, queries `"hazard"` entities and emits a warning audio cue
;;   plus a concise JSON event for downstream presentation/telemetry.
;; - All floating-point values are finite and canonical (+0.0, never -0.0 or NaN).

(module
  (import "aetheria_host" "query_tag"
    (func $query_tag (param i32 i32 i32 i32) (result i32)))
  (import "aetheria_host" "apply_impulse"
    (func $apply_impulse (param i32 i32 f32 f32) (result i32)))
  (import "aetheria_host" "emit_event"
    (func $emit_event (param i32 i32 i32 i32) (result i32)))
  (import "aetheria_host" "emit_cue"
    (func $emit_cue (param i32 i32 f32 f32 f32) (result i32)))
  (import "aetheria_host" "emit_ui_signal"
    (func $emit_ui_signal (param i32 i32 i32 i32) (result i32)))

  (memory (export "memory") 1)

  ;; Scratch buffer layout:
  ;;   0..128   query_tag output (up to 16 EntityId pairs of 8 bytes each)
  ;;   256..512 static UTF-8 string literals
  (data (i32.const 256) "platform")                  ;; len 8
  (data (i32.const 272) "hazard")                    ;; len 6
  (data (i32.const 288) "platform_system_ready")     ;; len 21
  (data (i32.const 320) "{\"cycle_ticks\":120}")     ;; len 19
  (data (i32.const 352) "hazard_pulse")              ;; len 12
  (data (i32.const 368) "{\"state\":\"active\"}")    ;; len 18
  (data (i32.const 400) "sfx_dash")                  ;; len 8
  (data (i32.const 416) "platform_phase")            ;; len 14
  (data (i32.const 448) "{\"dir\":1}")               ;; len 9
  (data (i32.const 464) "{\"dir\":-1}")              ;; len 10

  (func (export "alloc") (param $len i32) (result i32)
    (i32.const 512)
  )

  (func (export "on_load") (param $level_ptr i32) (param $level_len i32) (result i32)
    (drop (call $emit_event
      (i32.const 288) (i32.const 21)
      (i32.const 320) (i32.const 19)))
    (drop (call $emit_ui_signal
      (i32.const 416) (i32.const 14)
      (i32.const 448) (i32.const 9)))
    (i32.const 0)
  )

  (func (export "on_tick") (param $tick i64) (param $dt_ticks i32) (result i32)
    (local $count i32)
    (local $phase i64)
    (local $dx f32)

    ;; Ping-pong phase in [0, 120): first half moves +X, second half moves -X.
    (local.set $phase (i64.rem_u (local.get $tick) (i64.const 120)))
    (if (i64.lt_u (local.get $phase) (i64.const 60))
      (then
        (local.set $dx (f32.const 1.5))
      )
      (else
        (local.set $dx (f32.const -1.5))
      )
    )

    ;; Query up to 16 moving platforms in canonical EntityId order.
    (local.set $count (call $query_tag
      (i32.const 256) (i32.const 8)
      (i32.const 16) (i32.const 0)))

    (if (i32.gt_s (local.get $count) (i32.const 0))
      (then
        ;; Apply deterministic patrol impulse to the first platform entity.
        (drop (call $apply_impulse
          (i32.load (i32.const 0))
          (i32.load (i32.const 4))
          (local.get $dx)
          (f32.const 0.0)))
      )
    )

    ;; Emit phase flip telemetry at tick 0 and tick 60 of each cycle.
    (if (i64.eqz (local.get $phase))
      (then
        (drop (call $emit_ui_signal
          (i32.const 416) (i32.const 14)
          (i32.const 448) (i32.const 9)))
      )
    )
    (if (i64.eq (local.get $phase) (i64.const 60))
      (then
        (drop (call $emit_ui_signal
          (i32.const 416) (i32.const 14)
          (i32.const 464) (i32.const 10)))
      )
    )

    ;; Every 60 ticks, pulse active hazards with an event and warning cue.
    (if (i64.eqz (i64.rem_u (local.get $tick) (i64.const 60)))
      (then
        (if (i32.gt_s
              (call $query_tag (i32.const 272) (i32.const 6) (i32.const 8) (i32.const 0))
              (i32.const 0))
          (then
            (drop (call $emit_event
              (i32.const 352) (i32.const 12)
              (i32.const 368) (i32.const 18)))
            (drop (call $emit_cue
              (i32.const 400) (i32.const 8)
              (f32.const 0.0) (f32.const 0.0) (f32.const 0.5)))
          )
        )
      )
    )

    (i32.const 0)
  )
)
