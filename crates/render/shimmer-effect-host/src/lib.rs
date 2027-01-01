//! Runs user effects compiled to WebAssembly in a sandbox. An effect is a module without imports
//! that exports:
//!
//! - `memory`, its linear memory;
//! - `pixels() -> i32`, the address of its frame buffer: `WIDTH * HEIGHT` pixels, row by row,
//!   three bytes each (red, green, blue);
//! - `frame(t: f32)`, which draws the frame at `t` seconds into that buffer;
//! - optionally `set(index: i32, value: f32)`, which changes one of its settings;
//! - optionally `inputs() -> i32`, the address where the host writes the input block given to
//!   `Effect::render` before each frame.
//!
//! Memory is capped at `MEMORY` and each frame at `FUEL` instructions. An effect that traps, runs
//! out of fuel or fills most of its memory is recycled: its instance is dropped and a fresh one
//! starts with the same settings.

use shimmer_canvas::{Canvas, HEIGHT, WIDTH};
use wasmtime::{
    Config, Engine, Instance, InstanceAllocationStrategy, Memory, Module, PoolingAllocationConfig,
    Result, Store, TypedFunc, bail,
};

/// Most memory one effect may use, in bytes.
pub const MEMORY: usize = 16 << 20;
/// Instructions one frame may run: about 1,500 per canvas pixel, some 6 ms of work.
pub const FUEL: u64 = 100_000_000;
/// Instances the pool holds: 32 effects and spares for restarts. Each reserves `MEMORY` of address
/// space, committed only as it is used.
const SLOTS: u32 = 40;
const BUFFER: usize = WIDTH * HEIGHT * 3;

/// The compiler and the instance pool; one per process.
pub struct Host {
    engine: Engine,
}

impl Host {
    pub fn new() -> Result<Host> {
        let mut pool = PoolingAllocationConfig::default();
        pool.total_core_instances(SLOTS)
            .total_memories(SLOTS)
            .total_tables(SLOTS)
            .max_memory_size(MEMORY);
        let mut config = Config::new();
        config
            .consume_fuel(true)
            .memory_reservation(MEMORY as u64)
            .allocation_strategy(InstanceAllocationStrategy::Pooling(pool));
        Ok(Host {
            engine: Engine::new(&config)?,
        })
    }

    /// Compiles an effect (WebAssembly binary) and starts it.
    pub fn load(&self, wasm: &[u8]) -> Result<Effect> {
        let module = Module::new(&self.engine, wasm)?;
        if module.imports().len() > 0 {
            bail!("an effect imports nothing");
        }
        let running = Running::start(&self.engine, &module)?;
        Ok(Effect {
            engine: self.engine.clone(),
            module,
            running: Some(running),
            settings: Vec::new(),
            recycled: 0,
        })
    }
}

/// One loaded effect.
pub struct Effect {
    engine: Engine,
    module: Module,
    /// None after a failure or a recycle; the next frame starts a fresh one.
    running: Option<Running>,
    /// Every setting given, for fresh instances.
    settings: Vec<(i32, f32)>,
    recycled: u32,
}

struct Running {
    store: Store<()>,
    memory: Memory,
    pixels: usize,
    inputs: Option<usize>,
    frame: TypedFunc<f32, ()>,
    set: Option<TypedFunc<(i32, f32), ()>>,
}

impl Running {
    fn start(engine: &Engine, module: &Module) -> Result<Running> {
        let mut store = Store::new(engine, ());
        store.set_fuel(FUEL)?;
        let instance = Instance::new(&mut store, module, &[])?;
        let memory = instance.get_memory(&mut store, "memory");
        let Some(memory) = memory else {
            bail!("an effect exports its memory");
        };
        let pixels = instance.get_typed_func::<(), i32>(&mut store, "pixels")?;
        let pixels = pixels.call(&mut store, ())? as u32 as usize;
        if pixels + BUFFER > memory.data_size(&store) {
            bail!("the frame buffer lies outside the effect's memory");
        }
        let inputs = match instance.get_typed_func::<(), i32>(&mut store, "inputs") {
            Ok(f) => Some(f.call(&mut store, ())? as u32 as usize),
            Err(_) => None,
        };
        Ok(Running {
            frame: instance.get_typed_func(&mut store, "frame")?,
            set: instance.get_typed_func(&mut store, "set").ok(),
            store,
            memory,
            pixels,
            inputs,
        })
    }
}

impl Effect {
    /// Changes setting `index`, also for every fresh instance.
    pub fn set(&mut self, index: i32, value: f32) {
        match self.settings.iter_mut().find(|s| s.0 == index) {
            Some(s) => s.1 = value,
            None => self.settings.push((index, value)),
        }
        if let Some(r) = &mut self.running
            && let Some(set) = r.set.clone()
        {
            let _ = r.store.set_fuel(FUEL);
            if set.call(&mut r.store, (index, value)).is_err() {
                self.running = None;
            }
        }
    }

    /// Draws the frame at `t` seconds onto `c`, with `input` copied to the effect's `inputs`
    /// address when it exports one. On an error the canvas keeps what it had.
    pub fn render(&mut self, t: f32, input: &[u8], c: &mut Canvas) -> Result<()> {
        if self.running.is_none() {
            self.restart()?;
        }
        let r = self.running.as_mut().expect("started above");
        if let Some(at) = r.inputs {
            let Some(block) = r
                .memory
                .data_mut(&mut r.store)
                .get_mut(at..at + input.len())
            else {
                bail!("the input block lies outside the effect's memory");
            };
            block.copy_from_slice(input);
        }
        r.store.set_fuel(FUEL)?;
        if let Err(e) = r.frame.call(&mut r.store, t) {
            self.running = None;
            self.recycled += 1;
            return Err(e);
        }
        let data = r.memory.data(&r.store);
        let Some(buffer) = data.get(r.pixels..r.pixels + BUFFER) else {
            bail!("the frame buffer lies outside the effect's memory");
        };
        for (px, rgb) in c.px.iter_mut().zip(buffer.chunks_exact(3)) {
            *px = [rgb[0], rgb[1], rgb[2]];
        }
        // most of the memory in use: recycle
        if data.len() > MEMORY / 4 * 3 {
            self.running = None;
            self.recycled += 1;
        }
        Ok(())
    }

    /// An error from `render` in one short line.
    pub fn describe(e: &wasmtime::Error) -> String {
        use wasmtime::Trap;
        match e.downcast_ref::<Trap>() {
            Some(Trap::OutOfFuel) => "took longer than one frame allows".into(),
            Some(Trap::MemoryOutOfBounds) => "read or wrote outside its memory".into(),
            Some(Trap::UnreachableCodeReached) => "stopped on an error (a panic)".into(),
            Some(Trap::StackOverflow) => "ran out of stack".into(),
            Some(t) => format!("stopped: {t}"),
            None => e.to_string().lines().next().unwrap_or_default().into(),
        }
    }

    /// How many times the effect was recycled.
    pub fn recycled(&self) -> u32 {
        self.recycled
    }

    fn restart(&mut self) -> Result<()> {
        let mut r = Running::start(&self.engine, &self.module)?;
        if let Some(set) = r.set.clone() {
            for &(i, v) in &self.settings {
                r.store.set_fuel(FUEL)?;
                set.call(&mut r.store, (i, v))?;
            }
        }
        self.running = Some(r);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[global_allocator]
    static A: shimmer_diag::CountingAlloc = shimmer_diag::CountingAlloc;

    /// A frame buffer at 1024 filled with one colour: red is setting 0, green the frame's time.
    /// `extra` runs at the start of each frame.
    fn effect(extra: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
                (memory (export "memory") 4)
                (global $red (mut i32) (i32.const 0))
                (func (export "pixels") (result i32) (i32.const 1024))
                (func (export "set") (param i32 f32)
                    (if (i32.eqz (local.get 0))
                        (then (global.set $red (i32.trunc_f32_u (local.get 1))))))
                (func (export "frame") (param $t f32) (local $i i32)
                    {extra}
                    (local.set $i (i32.const 1024))
                    (loop $px
                        (i32.store8 (local.get $i) (global.get $red))
                        (i32.store8 (i32.add (local.get $i) (i32.const 1))
                            (i32.trunc_f32_u (local.get $t)))
                        (local.set $i (i32.add (local.get $i) (i32.const 3)))
                        (br_if $px (i32.lt_u (local.get $i) (i32.const {end}))))))"#,
            end = 1024 + BUFFER
        ))
        .unwrap()
    }

    #[test]
    fn an_effect_draws_with_its_settings_and_survives_a_restart() {
        let host = Host::new().unwrap();
        let mut e = host.load(&effect("")).unwrap();
        let mut c = Canvas::default();
        e.set(0, 200.0);
        e.render(7.0, &[], &mut c).unwrap();
        assert!(c.px.iter().all(|p| *p == [200, 7, 0]));
        // a fresh instance gets the setting again
        e.running = None;
        e.render(9.0, &[], &mut c).unwrap();
        assert_eq!(c.px[0], [200, 9, 0]);
        let before = shimmer_diag::allocations();
        for i in 0..10 {
            e.render(i as f32, &[], &mut c).unwrap();
        }
        assert_eq!(
            shimmer_diag::allocations(),
            before,
            "a frame allocates nothing"
        );
        assert!(
            host.load(&wat::parse_str("(module (import \"x\" \"y\" (func)))").unwrap())
                .is_err()
        );

        // the input block lands where `inputs` points
        let reader = wat::parse_str(
            r#"(module (memory (export "memory") 4)
                (func (export "pixels") (result i32) (i32.const 1024))
                (func (export "inputs") (result i32) (i32.const 200000))
                (func (export "frame") (param f32)
                    (memory.copy (i32.const 1024) (i32.const 200000) (i32.const 3))))"#,
        )
        .unwrap();
        let mut reader = host.load(&reader).unwrap();
        reader.render(0.0, &[7, 8, 9, 10], &mut c).unwrap();
        assert_eq!(c.px[0], [7, 8, 9]);
        assert!(
            reader.render(0.0, &[0; 70_000], &mut c).is_err(),
            "past its memory"
        );
    }

    #[test]
    fn a_leaking_effect_is_recycled_and_an_endless_one_stopped() {
        let host = Host::new().unwrap();
        let mut leaky = host
            .load(&effect("(drop (memory.grow (i32.const 1)))"))
            .unwrap();
        let mut c = Canvas::default();
        // 16 MB is 256 pages: three quarters fill within about 190 frames
        for i in 0..600 {
            leaky.render(i as f32, &[], &mut c).unwrap();
        }
        assert!(leaky.recycled() >= 3, "recycled {} times", leaky.recycled());
        let size = leaky
            .running
            .as_ref()
            .map_or(0, |r| r.memory.data_size(&r.store));
        assert!(
            size <= MEMORY / 4 * 3,
            "memory stays under the threshold: {size}"
        );
        // recycling returns the memory
        let commit = shimmer_diag::private_bytes().unwrap();
        for i in 0..3000 {
            leaky.render(i as f32, &[], &mut c).unwrap();
        }
        let grown = shimmer_diag::private_bytes().unwrap() as f64 - commit as f64;
        assert!(
            leaky.recycled() >= 15 && grown < 4e6,
            "commit grew {grown} bytes"
        );

        let mut endless = host.load(&effect("(loop $l (br $l))")).unwrap();
        let e = endless.render(0.0, &[], &mut c).unwrap_err();
        assert_eq!(Effect::describe(&e), "took longer than one frame allows");
        assert_eq!(endless.recycled(), 1);
    }
}
