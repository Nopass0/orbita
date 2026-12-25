;; Orbita module 1. Celsius -> Fahrenheit.
;; Save and run: module watch thermo 20
(module
  (memory (export "memory") 1)
  (data (i32.const 0) "°F")
  ;; Size in bytes in the high half, memory address in the low half.
  (func (export "text") (result i64) i64.const 0x300000000)
  (func (export "run") (param $c i32) (result i32)
    local.get $c
    i32.const 9
    i32.mul
    i32.const 5
    i32.div_s
    i32.const 32
    i32.add))
