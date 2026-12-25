;; Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.
;; A sample plugin: writes a space for every "_" in the names.
(module
  (memory (export "memory") 1)

  ;; The names are put at the start of the second block of 64 KB. Behind them is room for the
  ;; answer, which is never longer.
  (func (export "allocate") (param $length i32) (result i32)
    (drop (memory.grow
      (i32.add (i32.const 2) (i32.shr_u (local.get $length) (i32.const 15)))))
    (i32.const 65536))

  (func (export "rename") (param $from i32) (param $length i32) (result i64)
    (local $end i32) (local $start i32) (local $to i32) (local $letter i32) (local $skip i32)
    (local.set $end (i32.add (local.get $from) (local.get $length)))
    (local.set $start (local.get $end))
    (local.set $to (local.get $end))
    (block $done
      (loop $next
        (br_if $done (i32.ge_u (local.get $from) (local.get $end)))
        (local.set $letter (i32.load8_u (local.get $from)))
        (local.set $from (i32.add (local.get $from) (i32.const 1)))
        ;; After the name comes a tab and what else is known about the file.
        (if (i32.eq (local.get $letter) (i32.const 9))
          (then (local.set $skip (i32.const 1))))
        (if (i32.eq (local.get $letter) (i32.const 10))
          (then (local.set $skip (i32.const 0))))
        (br_if $next (local.get $skip))
        (if (i32.eq (local.get $letter) (i32.const 95))
          (then (local.set $letter (i32.const 32))))
        (i32.store8 (local.get $to) (local.get $letter))
        (local.set $to (i32.add (local.get $to) (i32.const 1)))
        (br $next)))
    ;; The place of the answer in the upper half, and its length in the lower half.
    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $start)) (i64.const 32))
      (i64.extend_i32_u (i32.sub (local.get $to) (local.get $start))))))
