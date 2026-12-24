;; Deterministic on-tick status regeneration script (aetheria:sim@0.2.0 ABI)
(module
  (import "aetheria_host" "emit_event"
    (func $emit_event (param i32 i32 i32 i32) (result i32)))

  (memory (export "memory") 1)
  (data (i32.const 64) "status_regen_tick")
  (data (i32.const 96) "{\"hp_bp\":25}")

  (func (export "on_tick") (param $tick i64) (param $dt_ticks i32) (result i32)
    (if (i64.eqz (i64.rem_u (local.get $tick) (i64.const 60)))
      (then
        (drop (call $emit_event
          (i32.const 64) (i32.const 17)
          (i32.const 96) (i32.const 12)))
      )
    )
    (i32.const 0)
  )
)
