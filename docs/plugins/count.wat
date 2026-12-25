;; Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.
;; A sample plugin: counts the lines of the selected files.
(module
  (memory (export "memory") 1)
  (data (i32.const 64) " lines in the selected files\0a")

  ;; Says that this plugin wants the contents of the files, too.
  (func (export "reads_content"))

  (func (export "allocate") (param $length i32) (result i32)
    (drop (memory.grow
      (i32.add (i32.const 1) (i32.shr_u (local.get $length) (i32.const 16)))))
    (i32.const 65536))

  (func (export "report") (param $at i32) (param $length i32) (result i64)
    (local $end i32) (local $lines i32) (local $out i32)
    (local.set $end (i32.add (local.get $at) (local.get $length)))
    ;; An empty line stands between the list of the files and their contents.
    (block $contents
      ;; Without files there is only the empty line.
      (if (i32.eq (i32.load8_u (local.get $at)) (i32.const 10))
        (then
          (local.set $at (i32.add (local.get $at) (i32.const 1)))
          (br $contents)))
      (loop $list
        (br_if $contents (i32.ge_u (i32.add (local.get $at) (i32.const 1)) (local.get $end)))
        (if (i32.eq (i32.load16_u align=1 (local.get $at)) (i32.const 0x0a0a))
          (then
            (local.set $at (i32.add (local.get $at) (i32.const 2)))
            (br $contents)))
        (local.set $at (i32.add (local.get $at) (i32.const 1)))
        (br $list)))
    (block $done
      (loop $next
        (br_if $done (i32.ge_u (local.get $at) (local.get $end)))
        (local.set $lines (i32.add (local.get $lines)
          (i32.eq (i32.load8_u (local.get $at)) (i32.const 10))))
        (local.set $at (i32.add (local.get $at) (i32.const 1)))
        (br $next)))
    ;; The digits, from the last one to the first, end where the text begins.
    (local.set $out (i32.const 64))
    (loop $digit
      (local.set $out (i32.sub (local.get $out) (i32.const 1)))
      (i32.store8 (local.get $out)
        (i32.add (i32.const 48) (i32.rem_u (local.get $lines) (i32.const 10))))
      (local.set $lines (i32.div_u (local.get $lines) (i32.const 10)))
      (br_if $digit (local.get $lines)))
    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
      (i64.extend_i32_u (i32.sub (i32.const 93) (local.get $out))))))
