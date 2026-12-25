;; A picture or animation as a user effect: shows one of its frames, each pixel twice as wide and
;; high. `picture.rs` appends the data: at 0 the number of frames (i32) and how many pass a second
;; (f32), from 193024 the frames, 160 by 100 pixels of three bytes.
(module
  (memory (export "memory") 47)
  (global $speed (mut f32) (f32.const 1))
  (func (export "pixels") (result i32) (i32.const 1024))
  (func (export "set") (param $index i32) (param $value f32)
    (global.set $speed (f32.div (local.get $value) (f32.const 100))))
  (func (export "frame") (param $t f32)
    (local $from i32) (local $to i32) (local $end i32) (local $rgb i32)
    (local.set $from (i32.add (i32.const 193024) (i32.mul (i32.const 48000)
      (i32.rem_u
        (i32.trunc_sat_f32_u (f32.mul (f32.mul (local.get $t) (global.get $speed)) (f32.load (i32.const 4))))
        (i32.load (i32.const 0))))))
    (local.set $to (i32.const 1024))
    (loop $row
      (local.set $end (i32.add (local.get $to) (i32.const 960)))
      (loop $pixel
        ;; three bytes as the low part of a word; the byte after them is written over next
        (local.set $rgb (i32.load align=1 (local.get $from)))
        (i32.store align=1 (local.get $to) (local.get $rgb))
        (i32.store align=1 (i32.add (local.get $to) (i32.const 3)) (local.get $rgb))
        (local.set $from (i32.add (local.get $from) (i32.const 3)))
        (local.set $to (i32.add (local.get $to) (i32.const 6)))
        (br_if $pixel (i32.lt_u (local.get $to) (local.get $end))))
      (memory.copy (local.get $to) (i32.sub (local.get $to) (i32.const 960)) (i32.const 960))
      (local.set $to (i32.add (local.get $to) (i32.const 960)))
      (br_if $row (i32.lt_u (local.get $to) (i32.const 193024))))))
