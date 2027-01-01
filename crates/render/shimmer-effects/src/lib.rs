//! Built-in effects. Each one draws the whole canvas from the time and a few shared settings;
//! drawing allocates nothing. The order of `Kind::ALL` is the order of the Effects page tiles.

use serde::{Deserialize, Serialize};
use shimmer_canvas::{Canvas, HEIGHT, Rgb, WIDTH};
use std::f32::consts::TAU;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

mod ambient;
pub use ambient::set_time_of_day;
mod games;
mod picture;
pub use picture::{PICTURE, PICTURE_FRAMES, picture_module};
mod user;
pub use user::{
    MOST as MOST_USER_EFFECTS, defaults as user_effect, in_folder as user_effect_in,
    inputs as user_inputs, is_loaded as user_effect_loaded, load as load_user_effects,
    problems as user_effect_problems,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    RainbowWave,
    Fire,
    Gradient,
    Ripple,
    Solid,
    Breathing,
    Twinkle,
    Spiral,
    ColourCycle,
    Comet,
    /// Overlapping waves in rainbow colours or between two colours, drifting.
    Plasma,
    /// Curtains of light hanging from the top, drifting sideways.
    Aurora,
    /// Drops falling down the canvas with fading trails.
    Rain,
    /// Slow blobs that merge and part.
    Lava,
    /// A palette of five colours flowing by or drifting in clouds.
    Palettes,
    /// Rings growing from spots of their own.
    Bubbles,
    /// A light running to and fro.
    Scanner,
    /// Warm light that flickers.
    Candle,
    /// Rockets bursting into sparks.
    Fireworks,
    /// Clouds lit by lightning.
    Storm,
    /// The local time as hands.
    Clock,
    /// The whole canvas between two colours with the loudness of what Windows plays.
    AudioPulse,
    /// Bars from the bottom, bass on the left to treble on the right.
    AudioSpectrum,
    /// The screen, or a picture sent to this PC, stretched over the canvas, so each LED shows the part it sits
    /// under.
    Screen,
    /// The whole canvas between two colours with how busy the processor is.
    ProcessorLoad,
    /// The whole canvas between two colours with how busy the graphics card is.
    GraphicsLoad,
    /// The whole canvas between two colours with how warm the graphics card is, 35 to 85 °C.
    GraphicsTemperature,
    /// Health, flashes, fire and the bomb from Counter-Strike 2's game state.
    CounterStrike,
    /// Health, mana, abilities, items, status, the time of day, respawn and moments from Dota
    /// 2's game state, each a part that can be turned off.
    #[serde(
        alias = "DotaHealth",
        alias = "DotaMana",
        alias = "DotaAbilities",
        alias = "DotaItems",
        alias = "DotaStatus",
        alias = "DotaDayNight",
        alias = "DotaRespawn",
        alias = "DotaMoments"
    )]
    Dota2,
    /// Health and the resource (mana, energy) from League of Legends' live client data.
    League,
    /// Rev lights from Forza's Data Out.
    Forza,
    /// Your team's colour, goals, overtime and the result from Rocket League's Stats API.
    RocketLeague,
    /// Lights, gear, throttle and warnings from Microsoft Flight Simulator (SimConnect).
    FlightSim,
    /// A ring from a spot of its own for every key pressed.
    Typing,
    /// One of the effects the user added (`load_user_effects`), picked by its first setting.
    User,
}

impl Kind {
    pub const ALL: [Kind; 35] = [
        Kind::RainbowWave,
        Kind::Fire,
        Kind::Gradient,
        Kind::Ripple,
        Kind::Solid,
        Kind::Breathing,
        Kind::Twinkle,
        Kind::Spiral,
        Kind::ColourCycle,
        Kind::Comet,
        Kind::Plasma,
        Kind::Aurora,
        Kind::Rain,
        Kind::Lava,
        Kind::Palettes,
        Kind::Bubbles,
        Kind::Scanner,
        Kind::Candle,
        Kind::Fireworks,
        Kind::Storm,
        Kind::Clock,
        Kind::AudioPulse,
        Kind::AudioSpectrum,
        Kind::Screen,
        Kind::ProcessorLoad,
        Kind::GraphicsLoad,
        Kind::GraphicsTemperature,
        Kind::CounterStrike,
        Kind::Dota2,
        Kind::League,
        Kind::Forza,
        Kind::RocketLeague,
        Kind::FlightSim,
        Kind::Typing,
        Kind::User,
    ];

    /// The name the window and the tray menu show.
    pub fn name(self) -> &'static str {
        match self {
            Kind::RainbowWave => "Rainbow wave",
            Kind::Fire => "Fire",
            Kind::Gradient => "Gradient",
            Kind::Ripple => "Ripple",
            Kind::Solid => "Solid colour",
            Kind::Breathing => "Breathing",
            Kind::Twinkle => "Twinkle",
            Kind::Spiral => "Spiral",
            Kind::ColourCycle => "Colour cycle",
            Kind::Comet => "Comet",
            Kind::Plasma => "Plasma",
            Kind::Aurora => "Aurora",
            Kind::Rain => "Rain",
            Kind::Lava => "Lava",
            Kind::Palettes => "Palettes",
            Kind::Bubbles => "Bubbles",
            Kind::Scanner => "Scanner",
            Kind::Candle => "Candle light",
            Kind::Fireworks => "Fireworks",
            Kind::Storm => "Thunderstorm",
            Kind::Clock => "Clock",
            Kind::AudioPulse => "Audio pulse",
            Kind::AudioSpectrum => "Audio spectrum",
            Kind::Screen => "Screen",
            Kind::ProcessorLoad => "Processor load",
            Kind::GraphicsLoad => "Graphics load",
            Kind::GraphicsTemperature => "Graphics temperature",
            Kind::CounterStrike => "Counter-Strike 2",
            Kind::Dota2 => "Dota 2",
            Kind::League => "League of Legends",
            Kind::Forza => "Forza",
            Kind::RocketLeague => "Rocket League",
            Kind::FlightSim => "Flight Simulator",
            Kind::Typing => "Typing",
            Kind::User => "Your effects",
        }
    }

    /// Whether the effect follows the audio input (which then has to run).
    pub fn hears(self) -> bool {
        matches!(self, Kind::AudioPulse | Kind::AudioSpectrum)
    }

    /// Whether the effect follows the screen (whose capture then has to run).
    pub fn sees(self) -> bool {
        self == Kind::Screen
    }

    /// Whether the effect draws from a live input (sound, screen, load, temperature, keys or a
    /// game), so it shows nothing useful without that input running.
    pub fn follows_input(self) -> bool {
        self.hears()
            || self.sees()
            || self.group() == 3
            || matches!(
                self,
                Kind::ProcessorLoad | Kind::GraphicsLoad | Kind::GraphicsTemperature | Kind::Typing
            )
    }

    /// The group the effect is listed under: 0 Ambient, 1 Audio, 2 Screen, 3 Games.
    pub fn group(self) -> u8 {
        match self {
            k if k.hears() => 1,
            k if k.sees() => 2,
            k if matches!(
                k,
                Kind::CounterStrike
                    | Kind::Dota2
                    | Kind::League
                    | Kind::Forza
                    | Kind::RocketLeague
                    | Kind::FlightSim
            ) =>
            {
                3
            }
            _ => 0,
        }
    }

    /// The settings the effect offers, in the order the window shows them. Speed, size and the
    /// two colours are kept in `Effect`, the rest in `Effect::extra`; the settings after a
    /// `Param::Part` belong to that part.
    pub fn params(self) -> &'static [Param] {
        use Param::{Colour, Colour2, Size, Speed};
        const ACROSS: usize = 6;
        const DOWN: usize = 7;
        match self {
            Kind::User => user::params(0),
            Kind::RainbowWave => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Wave width"),
                        num("Direction", 0, 0, 359, 0, "°"),
                        num("Saturation", 1, 0, 100, 100, "%"),
                    ]
                }
            }
            Kind::Fire => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Flame size"),
                        num("Height", 0, 10, 100, 100, "%"),
                        tint("Embers", 0, [255, 0, 0]),
                        tint("Flames", 1, [255, 160, 0]),
                        tint("Tips", 2, [255, 160, 40]),
                    ]
                }
            }
            Kind::Gradient => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Gradient width"),
                        Colour("From"),
                        Colour2("To"),
                        num("Direction", 0, 0, 359, 0, "°"),
                        choice("Colours", 1, &["Two", "Three"], 0),
                        tint("Middle colour", 0, [255, 255, 255]),
                    ]
                }
            }
            Kind::Ripple => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Ring spacing"),
                        Colour("Colour"),
                        Colour2("Background"),
                        num("Ring sharpness", 0, 0, 100, 0, "%"),
                        num("Centre across", ACROSS, 0, 100, 50, "%"),
                        num("Centre down", DOWN, 0, 100, 50, "%"),
                    ]
                }
            }
            Kind::Solid => &[Colour("Colour")],
            Kind::Breathing => {
                const {
                    &[
                        Speed("Speed"),
                        Colour("Colour"),
                        Colour2("Low colour"),
                        num("Lowest", 0, 0, 100, 0, "%"),
                    ]
                }
            }
            Kind::Twinkle => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Star size"),
                        Colour("Stars"),
                        Colour2("Background"),
                        num("Stars lit", 0, 5, 100, 34, "%"),
                        choice("Star colours", 1, &["One", "Two", "Rainbow"], 0),
                        tint("Second star colour", 0, [255, 200, 80]),
                    ]
                }
            }
            Kind::Spiral => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Twist"),
                        num("Arms", 0, 1, 8, 1, ""),
                        choice("Turns", 1, &["Clockwise", "Anticlockwise"], 0),
                        num("Saturation", 2, 0, 100, 100, "%"),
                        num("Centre across", ACROSS, 0, 100, 50, "%"),
                        num("Centre down", DOWN, 0, 100, 50, "%"),
                    ]
                }
            }
            Kind::ColourCycle => {
                const { &[Speed("Speed"), num("Saturation", 0, 0, 100, 100, "%")] }
            }
            Kind::Comet => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Tail length"),
                        Colour("Comet"),
                        Colour2("Background"),
                        num("Comets", 0, 1, 6, 1, ""),
                        num("Direction", 1, 0, 359, 0, "°"),
                    ]
                }
            }
            Kind::Plasma => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Blob size"),
                        choice("Colours", 0, &["Rainbow", "Between two colours"], 0),
                        Colour("First colour"),
                        Colour2("Second colour"),
                    ]
                }
            }
            Kind::Aurora => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Curtain width"),
                        Colour("Glow"),
                        Colour2("Tint"),
                        num("Height", 0, 0, 100, 50, "%"),
                        tint("Sky", 0, [0, 0, 0]),
                    ]
                }
            }
            Kind::Rain => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Drop spacing"),
                        Colour("Drops"),
                        Colour2("Background"),
                        num("Trail length", 0, 5, 100, 30, "%"),
                        choice("Falls", 1, &["Down", "Up"], 0),
                    ]
                }
            }
            Kind::Lava => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Blob size"),
                        Colour("Core"),
                        Colour2("Edge"),
                        num("Blobs", 0, 1, 8, 5, ""),
                        tint("Background", 0, [30, 3, 9]),
                    ]
                }
            }
            Kind::Palettes => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Width"),
                        choice("Palette", 0, ambient::PALETTE_NAMES, 0),
                        choice("Moves", 1, &["Across", "In clouds"], 0),
                        num("Direction", 2, 0, 359, 0, "°"),
                    ]
                }
            }
            Kind::Bubbles => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Bubble size"),
                        Colour("Bubbles"),
                        Colour2("Background"),
                        num("At once", 0, 1, 12, 6, ""),
                        choice("Bubble colours", 1, &["One", "Rainbow"], 0),
                    ]
                }
            }
            Kind::Scanner => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Width"),
                        Colour("Light"),
                        Colour2("Background"),
                        num("Direction", 0, 0, 359, 0, "°"),
                    ]
                }
            }
            Kind::Candle => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Flame width"),
                        Colour("Bright"),
                        Colour2("Dim"),
                        num("Flicker", 0, 0, 100, 60, "%"),
                    ]
                }
            }
            Kind::Fireworks => {
                const {
                    &[
                        Speed("Speed"),
                        Size("Burst size"),
                        num("At once", 0, 1, 6, 4, ""),
                        choice("Burst colours", 1, &["Rainbow", "One"], 0),
                        Colour("Colour"),
                        Colour2("Sky"),
                    ]
                }
            }
            Kind::Storm => {
                const {
                    &[
                        Speed("Wind"),
                        Size("Cloud size"),
                        Colour("Lightning"),
                        Colour2("Clouds"),
                        num("Lightning", 0, 0, 100, 40, "%"),
                    ]
                }
            }
            Kind::Clock => {
                const {
                    &[
                        Size("Hand width"),
                        Colour("Hour"),
                        Colour2("Minute"),
                        tint("Second", 0, [255, 60, 40]),
                        choice("Second hand", 0, &["Shown", "Hidden"], 0),
                        choice("Hour marks", 1, &["Shown", "Hidden"], 0),
                        num("Centre across", ACROSS, 0, 100, 50, "%"),
                        num("Centre down", DOWN, 0, 100, 50, "%"),
                    ]
                }
            }
            Kind::AudioPulse => {
                const {
                    &[
                        Speed("Wave speed"),
                        Colour("Loud"),
                        Colour2("Quiet"),
                        num("Centre across", ACROSS, 0, 100, 50, "%"),
                        num("Centre down", DOWN, 0, 100, 50, "%"),
                    ]
                }
            }
            Kind::AudioSpectrum => {
                const {
                    &[
                        Size("Height"),
                        Colour("Bottom"),
                        Colour2("Top"),
                        choice("Bands", 0, &["Bass at the left", "Bass in the middle"], 0),
                        choice("Rise from", 1, &["Bottom", "Top", "Middle"], 0),
                        tint("Background", 0, [0, 0, 0]),
                    ]
                }
            }
            Kind::Screen => {
                const {
                    &[
                        choice("Picture from", 1, &["PC screen", "TV (PicCap)"], 0),
                        Size("Colour boost"),
                        num("Brightness", 0, 10, 200, 100, "%"),
                    ]
                }
            }
            Kind::ProcessorLoad | Kind::GraphicsLoad => {
                const {
                    &[
                        Speed("Wave speed"),
                        Colour("Busy"),
                        Colour2("Idle"),
                        num("Centre across", ACROSS, 0, 100, 50, "%"),
                        num("Centre down", DOWN, 0, 100, 50, "%"),
                    ]
                }
            }
            Kind::GraphicsTemperature => {
                const {
                    &[
                        Speed("Wave speed"),
                        Colour("Hot"),
                        Colour2("Cool"),
                        num("Centre across", ACROSS, 0, 100, 50, "%"),
                        num("Centre down", DOWN, 0, 100, 50, "%"),
                    ]
                }
            }
            Kind::CounterStrike => {
                const {
                    &[
                        part("Health bar", 0, [0, 0, 320, 110]),
                        Colour("Full health"),
                        Colour2("Low health"),
                        choice("Fill direction", 0, FILLS, 0),
                        part("Armour", 4, [0, 110, 320, 40]),
                        tint("Armour colour", 3, [80, 140, 255]),
                        choice("Fill direction", 1, FILLS, 0),
                        part("Kills this round", 5, [0, 150, 320, 50]),
                        tint("Kills colour", 4, [255, 190, 40]),
                        part("Flash", 1, WHOLE),
                        tint("Flash colour", 0, [255, 255, 255]),
                        part("Fire", 2, WHOLE),
                        tint("Fire colour", 1, [255, 100, 0]),
                        part("Smoke", 7, WHOLE),
                        tint("Smoke colour", 7, [120, 120, 135]),
                        part("Bomb", 3, WHOLE),
                        tint("Bomb colour", 2, [255, 0, 0]),
                        part("Round won or lost", 6, WHOLE),
                        tint("Counter-Terrorists", 5, [90, 150, 255]),
                        tint("Terrorists", 6, [255, 170, 40]),
                    ]
                }
            }
            Kind::Dota2 => {
                const {
                    &[
                        part("Health", 0, [0, 0, 320, 75]),
                        tint("Full health", 0, [40, 220, 120]),
                        tint("Low health", 1, [255, 40, 40]),
                        choice("Fill direction", 0, FILLS, 0),
                        part("Mana", 1, [0, 75, 320, 38]),
                        tint("Mana", 2, [40, 110, 255]),
                        tint("Empty", 3, [6, 10, 30]),
                        choice("Fill direction", 1, FILLS, 0),
                        part("Abilities", 2, [0, 113, 320, 50]),
                        tint("Ready", 4, [40, 200, 255]),
                        tint("Ultimate ready", 5, [255, 170, 0]),
                        choice("Fill direction", 2, FILLS, 0),
                        part("Items", 3, [0, 163, 320, 37]),
                        tint("Ready", 6, [255, 200, 60]),
                        tint("Recovering", 7, [60, 40, 10]),
                        choice("Fill direction", 3, FILLS, 0),
                        part("Disables", 4, WHOLE),
                        tint("Stunned", 8, [255, 210, 60]),
                        tint("Hexed", 16, [140, 255, 90]),
                        tint("Silenced", 9, [170, 70, 255]),
                        tint("Disarmed", 17, [230, 50, 40]),
                        part("Buffs", 10, WHOLE),
                        tint("Magic immune", 18, [255, 200, 60]),
                        tint("Smoked", 19, [60, 80, 120]),
                        part("Day and night", 5, WHOLE),
                        tint("Day", 10, [70, 50, 10]),
                        tint("Night", 11, [10, 20, 90]),
                        part("Death and respawn", 6, WHOLE),
                        tint("Respawning", 12, [200, 20, 20]),
                        tint("Buyback ready", 13, [255, 200, 0]),
                        choice("Fill direction", 4, FILLS, 0),
                        part("Kills", 7, WHOLE),
                        tint("Kill", 20, [255, 20, 20]),
                        part("Level up", 8, WHOLE),
                        tint("Level up", 21, [255, 190, 40]),
                        part("Teleport", 9, WHOLE),
                        tint("Teleport", 22, [40, 230, 255]),
                        part("Match result", 11, WHOLE),
                        tint("Radiant wins", 14, [40, 220, 120]),
                        tint("Dire wins", 15, [255, 40, 40]),
                    ]
                }
            }
            Kind::League => {
                const {
                    &[
                        part("Health", 0, [0, 0, 320, 100]),
                        Colour("Full health"),
                        Colour2("Low health"),
                        choice("Fill direction", 0, FILLS, 0),
                        part("Mana or energy", 1, [0, 100, 320, 100]),
                        tint("Mana or energy", 0, [40, 110, 255]),
                        choice("Fill direction", 1, FILLS, 0),
                        part("Level up", 2, WHOLE),
                    ]
                }
            }
            Kind::FlightSim => {
                const {
                    &[
                        part("Throttle", 0, [0, 170, 320, 30]),
                        Colour("Idle"),
                        Colour2("Full throttle"),
                        part("Landing gear", 1, [120, 130, 80, 30]),
                        part("Navigation lights", 2, WHOLE),
                        part("Beacon", 3, WHOLE),
                        part("Strobes", 4, WHOLE),
                        part("Landing lights", 5, WHOLE),
                        tint("Landing light colour", 0, [255, 236, 200]),
                        part("Autopilot", 6, [0, 0, 320, 20]),
                        tint("Autopilot colour", 1, [40, 200, 255]),
                        part("Stall and overspeed", 7, WHOLE),
                    ]
                }
            }
            Kind::Forza => {
                const {
                    &[
                        part("Rev lights", 0, [0, 0, 320, 60]),
                        Colour("Low revs"),
                        Colour2("Redline"),
                        num("Shift light at", 0, 50, 100, 90, "%"),
                        part("Brake light", 1, [0, 150, 320, 50]),
                        tint("Brake colour", 0, [255, 0, 0]),
                        part("Sliding", 3, WHOLE),
                        tint("Sliding colour", 1, [255, 140, 0]),
                        part("Speed", 4, WHOLE),
                        tint("Streaks colour", 2, [40, 80, 160]),
                        part("Gear change", 2, WHOLE),
                    ]
                }
            }
            Kind::RocketLeague => {
                const {
                    &[
                        Colour("Blue team"),
                        Colour2("Orange team"),
                        choice("Team colours", 1, TEAM_COLOURS, 0),
                        part("Pitch and ball", 0, WHOLE),
                        part("Score", 8, [0, 0, 320, 36]),
                        part("Boost (spectating)", 1, [0, 164, 320, 36]),
                        choice("Fill direction", 0, FILLS, 0),
                        part("Ball hits", 6, WHOLE),
                        tint("Crossbar", 0, [230, 235, 255]),
                        part("Clock and overtime", 3, WHOLE),
                        tint("Last seconds", 4, [255, 170, 40]),
                        part("Kickoff", 5, WHOLE),
                        part("Your plays", 7, WHOLE),
                        tint("Save", 1, [80, 200, 255]),
                        tint("Demolition", 3, [255, 120, 30]),
                        part("Goals", 2, WHOLE),
                        part("Result", 4, WHOLE),
                        tint("Win", 5, [255, 200, 60]),
                    ]
                }
            }
            Kind::Typing => {
                const {
                    &[
                        Speed("Ring speed"),
                        Size("Ring width"),
                        Colour("Ring"),
                        Colour2("Background"),
                        num("Fade time", 0, 300, 5000, 1500, " ms"),
                    ]
                }
            }
        }
    }

    /// The game events a demo can play (`demo`), each with its length in seconds; none for an
    /// effect that follows no game.
    pub fn events(self) -> &'static [(&'static str, f32)] {
        match self {
            Kind::Dota2 => &[
                ("Hurt", 2.0),
                ("Healed", 2.0),
                ("Low health", 4.0),
                ("Low mana", 4.0),
                ("Level up", 2.0),
                ("Kill", 2.0),
                ("Cast an ability", 6.0),
                ("Ultimate ready", 4.0),
                ("Teleport", 3.6),
                ("Stunned", 3.0),
                ("Silenced", 3.0),
                ("Hexed", 3.0),
                ("Disarmed", 3.0),
                ("Broken", 3.0),
                ("Magic immune", 3.0),
                ("Smoked", 4.0),
                ("Night", 4.0),
                ("Death and respawn", 8.0),
                ("Buyback ready", 6.0),
                ("Radiant wins", 4.0),
                ("Dire wins", 4.0),
            ],
            Kind::CounterStrike => &[
                ("Hurt", 2.0),
                ("Armour hit", 2.0),
                ("Low health", 4.0),
                ("Kill", 2.0),
                ("Flashed", 3.0),
                ("Burning", 3.0),
                ("In a smoke", 4.0),
                ("Bomb planted", 10.0),
                ("Bomb defused", 2.5),
                ("Bomb exploded", 3.0),
                ("Round won", 4.0),
                ("Round lost", 4.0),
                ("Death", 3.0),
            ],
            Kind::League => &[
                ("Hurt", 2.0),
                ("Healed", 2.0),
                ("Low health", 4.0),
                ("Low mana", 4.0),
                ("Level up", 2.0),
                ("Death", 3.0),
            ],
            Kind::RocketLeague => &[
                ("Kickoff", 5.0),
                ("Ball hit", 1.5),
                ("Your touch", 1.5),
                ("Your team on the ball", 4.0),
                ("Your shot", 2.0),
                ("Save", 2.0),
                ("Epic save", 2.5),
                ("Assist", 2.0),
                ("Demolition", 2.0),
                ("Demolished", 4.0),
                ("Crossbar", 2.0),
                ("Goal for your team", 4.5),
                ("Your goal", 4.5),
                ("Goal against", 4.5),
                ("Goal replay", 4.0),
                ("Last 10 seconds", 6.0),
                ("Overtime", 4.0),
                ("Win", 5.0),
                ("Loss", 5.0),
                ("Boost (spectating)", 4.0),
                ("Supersonic (spectating)", 3.0),
            ],
            Kind::FlightSim => &[
                ("Lights on", 4.0),
                ("Gear down", 4.0),
                ("Take-off", 4.0),
                ("Stall warning", 3.0),
                ("Overspeed", 3.0),
            ],
            Kind::Forza => &[
                ("Rev to the redline", 4.0),
                ("Gear change", 2.0),
                ("Hard braking", 3.0),
                ("Sliding", 3.0),
            ],
            _ => &[],
        }
    }

    /// The parts (`Param::Part` bits) from the lowest to the top one, as they cover each other
    /// until moved (`Extra::order`).
    pub fn part_order(self) -> &'static [u8] {
        match self {
            Kind::Dota2 => &[5, 0, 1, 2, 3, 10, 4, 6, 9, 8, 7, 11],
            Kind::CounterStrike => &[3, 0, 4, 5, 2, 7, 6, 1],
            Kind::League => &[0, 1, 2],
            Kind::Forza => &[4, 0, 1, 3, 2],
            Kind::FlightSim => &[2, 5, 0, 1, 6, 3, 4, 7],
            Kind::RocketLeague => &[0, 8, 1, 6, 3, 5, 7, 2, 4],
            _ => &[],
        }
    }

    pub fn defaults(self) -> Effect {
        let (colour, colour2) = match self {
            Kind::Gradient => ([59, 107, 255], [168, 85, 247]),
            Kind::Ripple => ([34, 211, 238], [0; 3]),
            Kind::Solid => ([255, 176, 32], [0; 3]),
            Kind::Breathing => ([168, 85, 247], [0; 3]),
            Kind::Twinkle => ([255, 255, 255], [18, 21, 48]),
            Kind::Typing => ([34, 211, 238], [6, 8, 20]),
            Kind::Comet => ([120, 220, 255], [0; 3]),
            Kind::Aurora => ([40, 255, 140], [150, 60, 255]),
            Kind::Rain => ([120, 200, 255], [4, 8, 20]),
            Kind::Lava => ([255, 150, 0], [200, 20, 60]),
            Kind::Plasma => ([168, 85, 247], [34, 211, 238]),
            Kind::Bubbles => ([120, 220, 255], [0, 8, 30]),
            Kind::Scanner => ([255, 20, 20], [12, 0, 0]),
            Kind::Candle => ([255, 150, 40], [120, 30, 0]),
            Kind::Fireworks => ([255, 200, 80], [0, 0, 10]),
            Kind::Storm => ([220, 230, 255], [30, 40, 90]),
            Kind::Clock => ([255, 176, 32], [60, 150, 255]),
            Kind::AudioPulse => ([255, 40, 140], [12, 0, 36]),
            Kind::AudioSpectrum => ([40, 220, 120], [255, 60, 40]),
            Kind::ProcessorLoad | Kind::GraphicsLoad => ([255, 60, 40], [40, 220, 120]),
            Kind::GraphicsTemperature => ([255, 60, 40], [40, 140, 255]),
            Kind::Forza => ([40, 220, 120], [255, 30, 30]),
            Kind::FlightSim => ([40, 200, 120], [255, 140, 0]),
            Kind::RocketLeague => ([0, 90, 255], [255, 110, 0]),
            Kind::CounterStrike | Kind::Dota2 | Kind::League => ([40, 220, 120], [255, 40, 40]),
            _ => ([255; 3], [0; 3]),
        };
        let mut extra = Extra::default();
        for p in self.params() {
            match *p {
                Param::Number { slot, default, .. } | Param::Choice { slot, default, .. } => {
                    extra.numbers[slot] = default
                }
                Param::Tint { slot, default, .. } => extra.colours[slot] = default,
                _ => {}
            }
        }
        Effect {
            kind: self,
            speed: 40,
            size: 50,
            colour,
            colour2,
            extra,
        }
    }
}

/// One setting an effect offers (`Kind::params`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Param {
    /// `Effect::speed`, 0 to 100, under this label.
    Speed(&'static str),
    /// `Effect::size`, 1 to 100.
    Size(&'static str),
    /// `Effect::colour`.
    Colour(&'static str),
    /// `Effect::colour2`.
    Colour2(&'static str),
    /// A number in `Extra::numbers[slot]`, from `min` to `max`, shown with `unit`.
    Number {
        label: &'static str,
        slot: usize,
        min: u16,
        max: u16,
        default: u16,
        unit: &'static str,
    },
    /// One of `options`, by index, in `Extra::numbers[slot]`.
    Choice {
        label: &'static str,
        slot: usize,
        options: &'static [&'static str],
        default: u16,
    },
    /// A colour in `Extra::colours[slot]`.
    Tint {
        label: &'static str,
        slot: usize,
        default: Rgb,
    },
    /// A part of the effect that can be turned off (bit `bit` of `Extra::parts_off`), drawn in
    /// a box of its own (x, y, width, height in canvas pixels; `Extra::places` moves it); the
    /// settings after it, up to the next part, are that part's.
    Part {
        label: &'static str,
        bit: u8,
        place: [u16; 4],
    },
}

const fn num(
    label: &'static str,
    slot: usize,
    min: u16,
    max: u16,
    default: u16,
    unit: &'static str,
) -> Param {
    Param::Number {
        label,
        slot,
        min,
        max,
        default,
        unit,
    }
}

const fn choice(
    label: &'static str,
    slot: usize,
    options: &'static [&'static str],
    default: u16,
) -> Param {
    Param::Choice {
        label,
        slot,
        options,
        default,
    }
}

const fn tint(label: &'static str, slot: usize, default: Rgb) -> Param {
    Param::Tint {
        label,
        slot,
        default,
    }
}

const fn part(label: &'static str, bit: u8, place: [u16; 4]) -> Param {
    Param::Part { label, bit, place }
}

/// A part's box over the whole canvas.
const WHOLE: [u16; 4] = [0, 0, WIDTH as u16, HEIGHT as u16];

/// Parts an effect can have (`Param::Part`).
pub const PARTS: usize = 12;

/// Numbers an effect can keep besides speed and size (`Param::Number`, `Param::Choice`).
pub const NUMBERS: usize = 8;
/// Colours an effect can keep besides its two (`Param::Tint`).
pub const TINTS: usize = 24;

/// An effect's settings beyond speed, size and its two colours, as its `Kind::params` name them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extra {
    pub numbers: [u16; NUMBERS],
    pub colours: [Rgb; TINTS],
    /// Parts turned off, one bit each (`Param::Part`); 0 is every part on.
    #[serde(default)]
    pub parts_off: u16,
    /// Each part's box (x, y, width, height in canvas pixels) where it was moved; a width of 0
    /// keeps the part's own place.
    #[serde(default)]
    pub places: [[u16; 4]; PARTS],
    /// The parts from the lowest to the top one, where they were reordered; anything but an
    /// order of the kind's parts keeps `Kind::part_order`.
    #[serde(default)]
    pub order: [u8; PARTS],
}

/// An effect and its settings. `speed` and `size` run 0 to 100; each kind uses the settings that
/// make sense for it (`Kind::params`). Read without `extra` (an older file), it gets the kind's
/// defaults there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Stored")]
pub struct Effect {
    pub kind: Kind,
    pub speed: u8,
    pub size: u8,
    pub colour: Rgb,
    pub colour2: Rgb,
    pub extra: Extra,
}

#[derive(Deserialize)]
struct Stored {
    kind: Kind,
    speed: u8,
    size: u8,
    colour: Rgb,
    colour2: Rgb,
    #[serde(default)]
    extra: Option<StoredExtra>,
}

/// `Extra` as a file holds it: lists of any length, so a file saved while an effect had fewer
/// settings keeps them and takes the kind's defaults for the rest.
#[derive(Deserialize)]
struct StoredExtra {
    #[serde(default)]
    numbers: Vec<u16>,
    #[serde(default)]
    colours: Vec<Rgb>,
    #[serde(default)]
    parts_off: u16,
    #[serde(default)]
    places: Vec<[u16; 4]>,
    #[serde(default)]
    order: Vec<u8>,
}

impl From<Stored> for Effect {
    fn from(s: Stored) -> Self {
        let mut extra = s.kind.defaults().extra;
        if let Some(x) = s.extra {
            fn fill<T: Copy>(to: &mut [T], from: &[T]) {
                let n = to.len().min(from.len());
                to[..n].copy_from_slice(&from[..n]);
            }
            fill(&mut extra.numbers, &x.numbers);
            fill(&mut extra.colours, &x.colours);
            fill(&mut extra.places, &x.places);
            fill(&mut extra.order, &x.order);
            extra.parts_off = x.parts_off;
        }
        Effect {
            kind: s.kind,
            speed: s.speed,
            size: s.size,
            colour: s.colour,
            colour2: s.colour2,
            extra,
        }
    }
}

impl Effect {
    /// The settings this effect offers: its kind's, or for a user effect the picked one's.
    pub fn params(&self) -> &'static [Param] {
        match self.kind {
            Kind::User => user::params(self.extra.numbers[0]),
            k => k.params(),
        }
    }

    /// Extra number `slot` (`Param::Number`, `Param::Choice`); a user effect's picker gives the
    /// place of the effect in it.
    pub fn number(&self, slot: usize) -> u16 {
        match (self.kind, slot) {
            (Kind::User, 0) => user::place(self.extra.numbers[0]),
            _ => self.extra.numbers[slot],
        }
    }

    /// Whether the effect follows a picture sent to this PC (`set_remote`) in place of the screen's.
    pub fn sees_remote(&self) -> bool {
        self.kind.sees() && self.number(1) == 1
    }

    /// Extra colour `slot` (`Param::Tint`).
    pub fn tint(&self, slot: usize) -> Rgb {
        self.extra.colours[slot]
    }

    /// Whether part `bit` is on (`Param::Part`).
    pub fn part_on(&self, bit: u8) -> bool {
        self.extra.parts_off & 1 << bit == 0
    }

    /// The parts from the lowest to the top one (`Kind::part_order`, or as reordered), and how
    /// many there are.
    pub fn parts(&self) -> ([u8; PARTS], usize) {
        let own = self.kind.part_order();
        let n = own.len();
        let moved = &self.extra.order[..n];
        let mut out = [0; PARTS];
        if own.iter().all(|b| moved.contains(b)) {
            out[..n].copy_from_slice(moved);
        } else {
            out[..n].copy_from_slice(own);
        }
        (out, n)
    }

    /// Moves part `bit` one step up (towards the top, over the others) or down.
    pub fn move_part(&mut self, bit: u8, up: bool) {
        let (mut order, n) = self.parts();
        let Some(i) = order[..n].iter().position(|&b| b == bit) else {
            return;
        };
        let j = if up { i + 1 } else { i.wrapping_sub(1) };
        if j < n {
            order.swap(i, j);
            self.extra.order = order;
        }
    }

    /// Part `bit`'s box (x, y, width, height in canvas pixels): where it was moved, else its own
    /// place.
    pub fn place(&self, bit: u8) -> [f32; 4] {
        let moved = self.extra.places[usize::from(bit) % PARTS];
        let own = self.params().iter().find_map(|p| match *p {
            Param::Part { bit: b, place, .. } if b == bit => Some(place),
            _ => None,
        });
        let [x, y, w, h] = if moved[2] > 0 {
            moved
        } else {
            own.unwrap_or(WHOLE)
        };
        [x, y, w.max(1), h.max(1)].map(f32::from)
    }

    /// The slots part `bit` shows one after another along its fill direction (Dota 2's
    /// abilities as the game reports them and its six item slots): each slot's number (from 0)
    /// with its box in canvas pixels (two halves when filling from the middle), and the
    /// ultimate's slot (from 1, 0 for none). Empty for a part without slots.
    pub fn slots(&self, bit: u8) -> (Vec<(usize, [f32; 4])>, usize) {
        let (n, ult, fill) = match (self.kind, bit) {
            (Kind::Dota2, 2) => {
                let g = game(Kind::Dota2);
                let n = (g.ability_slots as usize).clamp(1, 6);
                (n, g.ultimate_slot as usize, self.number(2))
            }
            (Kind::Dota2, 3) => (6, 0, self.number(3)),
            _ => return (Vec::new(), 0),
        };
        let [x, y, w, h] = self.place(bit);
        let k = n as f32;
        let cells = (0..n)
            .flat_map(|i| {
                let (a, b) = (i as f32 / k, (i + 1) as f32 / k);
                let boxes = match fill {
                    1 => vec![[x + w * (1.0 - b), y, w / k, h]],
                    2 => vec![[x, y + h * (1.0 - b), w, h / k]],
                    3 => vec![[x, y + h * a, w, h / k]],
                    4 => vec![
                        [x + w * (0.5 + a / 2.0), y, w / k / 2.0, h],
                        [x + w * (0.5 - b / 2.0), y, w / k / 2.0, h],
                    ],
                    _ => vec![[x + w * a, y, w / k, h]],
                };
                boxes.into_iter().map(move |c| (i, c))
            })
            .collect();
        (cells, ult)
    }

    /// The centre the effect works around (`Centre across`, `Centre down`), in canvas pixels.
    fn centre(&self) -> (f32, f32) {
        let at = |slot: usize, n: f32| f32::from(self.number(slot).min(100)) / 100.0 * n;
        (at(6, WIDTH as f32), at(7, HEIGHT as f32))
    }

    /// Draws the effect at `t` seconds after it started.
    pub fn render(&self, t: f64, c: &mut Canvas) {
        let rate = f64::from(self.speed.min(100)) / 100.0; // cycles per second at full speed: 1
        let phase = (t * rate).fract() as f32;
        let size = f32::from(self.size.clamp(1, 100)) / 50.0; // 1 at the default
        let (a, b) = (self.colour, self.colour2);
        let (w, h) = (WIDTH as f32, HEIGHT as f32);
        let share = |slot: usize| f32::from(self.number(slot).min(100)) / 100.0;
        // a direction in degrees as the step along it per pixel across and down
        let towards = |slot: usize| {
            let r = f32::from(self.number(slot) % 360).to_radians();
            (r.cos(), r.sin())
        };
        match self.kind {
            Kind::User => user::render(self, t, c),
            Kind::Palettes => ambient::palettes(self, t, c),
            Kind::Bubbles => ambient::bubbles(self, t, c),
            Kind::Scanner => ambient::scanner(self, t, c),
            Kind::Candle => ambient::candle(self, t, c),
            Kind::Fireworks => ambient::fireworks(self, t, c),
            Kind::Storm => ambient::storm(self, t, c),
            Kind::Clock => ambient::clock_face(self, c),
            Kind::Solid => c.paint(|_, _| a),
            // the whole canvas one colour, round the wheel every 10 s at the default speed
            Kind::ColourCycle => {
                let colour = grey_to(hue((t * rate * 0.25) as f32), share(0));
                c.paint(|_, _| colour)
            }
            // heads crossing the canvas in the chosen direction, each with a tail fading behind it,
            // over the second colour; several comets share the way evenly
            Kind::Comet => {
                let (dx, dy) = towards(1);
                let span = w * dx.abs() + h * dy.abs();
                let start = (w * dx).min(0.0) + (h * dy).min(0.0);
                let tail = span * 0.25 * size;
                let n = self.number(0).clamp(1, 6);
                c.paint(|x, y| {
                    let along = x as f32 * dx + y as f32 * dy - start;
                    let v = (0..n).fold(0.0f32, |v, k| {
                        let head = (phase + f32::from(k) / f32::from(n)).fract() * (span + tail);
                        let d = head - along;
                        v.max(if (0.0..tail).contains(&d) {
                            (1.0 - d / tail).powi(2)
                        } else {
                            0.0
                        })
                    });
                    mix(b, a, v)
                })
            }
            // loudness rings outward from the centre: each light shows the level of a moment ago,
            // later the farther out; it reaches the corners in 2 s at the lowest speed, 0.2 s at full
            Kind::AudioPulse => rings(
                c,
                &LEVELS.recent::<RINGS>(1000.0 * (2.0 - 1.8 * rate as f32), audio().level),
                a,
                b,
                self.centre(),
            ),
            // the same rings, slower: 10 s to the corners at the lowest speed, 2 s at full
            Kind::ProcessorLoad => rings(
                c,
                &LOADS.recent::<RINGS>(1000.0 * (10.0 - 8.0 * rate as f32), load()),
                a,
                b,
                self.centre(),
            ),
            Kind::GraphicsLoad => rings(
                c,
                &GRAPHICS_LOADS
                    .recent::<RINGS>(1000.0 * (10.0 - 8.0 * rate as f32), graphics_load()),
                a,
                b,
                self.centre(),
            ),
            Kind::GraphicsTemperature => {
                let past = TEMPERATURES
                    .recent::<RINGS>(1000.0 * (10.0 - 8.0 * rate as f32), graphics_temperature());
                let past = past.map(|t| ((t - 35.0) / 50.0).clamp(0.0, 1.0));
                rings(c, &past, a, b, self.centre())
            }
            Kind::CounterStrike => games::counter_strike(self, t as f32, c),
            Kind::Dota2 => games::dota(self, t as f32, c),
            Kind::League => games::league(self, t as f32, c),
            Kind::Forza => games::forza(self, t as f32, c),
            Kind::FlightSim => games::flight_sim(self, t as f32, c),
            Kind::RocketLeague => games::rocket_league(self, t as f32, c),
            // the bands from bass to treble (or bass in the middle, treble at both edges), a
            // smooth line through their tops; one height a column, worked out once
            Kind::AudioSpectrum => {
                let s = audio();
                let middle = self.number(0) == 1;
                let mut tops = [0.0f32; WIDTH];
                for (x, top) in tops.iter_mut().enumerate() {
                    let across = x as f32 / (w - 1.0);
                    let across = if middle {
                        (2.0 * across - 1.0).abs()
                    } else {
                        across
                    };
                    let p = across * (BANDS - 1) as f32;
                    let i = (p as usize).min(BANDS - 2);
                    let f = p - i as f32;
                    *top = ((s.bands[i] + (s.bands[i + 1] - s.bands[i]) * f) * size).min(1.0);
                }
                let (from, back) = (self.number(1), self.tint(0));
                c.paint(|x, y| {
                    let down = y as f32 / h;
                    // how far up the bar this row is, 0 where the bars start
                    let up = match from {
                        1 => down,
                        2 => (2.0 * down - 1.0).abs(),
                        _ => 1.0 - down,
                    };
                    if up < tops[x] { mix(a, b, up) } else { back }
                })
            }
            // Size is the colour boost: 1x (as on screen) at the default, 2x at full, grey at the
            // lowest; Brightness scales the result
            Kind::Screen => {
                let bright = f32::from(self.number(0).clamp(10, 200)) / 100.0;
                let picture = if self.sees_remote() {
                    remote_at
                } else {
                    screen_at
                };
                c.paint(|x, y| {
                    let p = picture(
                        (x as f32 + 0.5) / WIDTH as f32,
                        (y as f32 + 0.5) / HEIGHT as f32,
                    );
                    let grey = (p[0] + p[1] + p[2]) / 3.0;
                    p.map(|v| {
                        ((grey + (v - grey) * size) * bright)
                            .clamp(0.0, 255.0)
                            .round() as u8
                    })
                })
            }
            Kind::RainbowWave => {
                let (dx, dy) = towards(0);
                let sat = share(1);
                c.paint(|x, y| {
                    let along = x as f32 * dx + y as f32 * dy;
                    grey_to(hue(along / (w * size) - phase), sat)
                })
            }
            Kind::Gradient => {
                let (dx, dy) = towards(0);
                let (three, middle) = (self.number(1) == 1, self.tint(0));
                c.paint(|x, y| {
                    let along = (x as f32 * dx + y as f32 * dy) / w;
                    let p = (along * 0.5 / size + phase).rem_euclid(1.0);
                    let v = 1.0 - (2.0 * p - 1.0).abs(); // there and back, so the scroll has no seam
                    match three {
                        true if v < 0.5 => mix(a, middle, v * 2.0),
                        true => mix(middle, b, v * 2.0 - 1.0),
                        false => mix(a, b, v),
                    }
                })
            }
            Kind::Breathing => {
                let low = share(0);
                let v = low + (1.0 - low) * (0.5 - 0.5 * (TAU * phase).cos());
                let colour = mix(b, a, v);
                c.paint(|_, _| colour)
            }
            Kind::Ripple => {
                let (cx, cy) = self.centre();
                let sharp = 1.0 + 9.0 * share(0);
                c.paint(|x, y| {
                    let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                    let v = 0.5 + 0.5 * (TAU * (d / (60.0 * size) - phase)).cos();
                    mix(b, a, v.powf(sharp))
                })
            }
            // each key press sends a ring out from where its key sits on a keyboard stretched over
            // the canvas, fading over the fade time; Speed is how fast the rings grow, Size how thick
            Kind::Typing => {
                let life = f32::from(self.number(0).clamp(300, 5000)) / 1000.0;
                let now = clock_ms();
                let (mut rings, mut n) = ([(0.0f32, 0.0f32, 0.0f32); KEYS.len()], 0);
                for (k, spot) in KEYS.iter().zip(&KEY_AT) {
                    let at = k.load(Relaxed);
                    let age = now.saturating_sub(at) as f32 / 1000.0;
                    if at != 0 && age < life {
                        let (across, down) = unpack_spot(spot.load(Relaxed));
                        rings[n] = (across * w, down * h, age);
                        n += 1;
                    }
                }
                let (speed, thick) = (60.0 + 300.0 * rate as f32, 10.0 * size);
                c.paint(|x, y| {
                    let v = rings[..n].iter().fold(0.0f32, |v, &(cx, cy, age)| {
                        let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                        v.max((1.0 - (d - age * speed).abs() / thick).max(0.0) * (1.0 - age / life))
                    });
                    mix(b, a, v)
                })
            }
            Kind::Spiral => {
                let (cx, cy) = self.centre();
                let arms = f32::from(self.number(0).clamp(1, 8));
                let turn = if self.number(1) == 1 { -phase } else { phase };
                let sat = share(2);
                c.paint(|x, y| {
                    let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                    let d = (dx * dx + dy * dy).sqrt();
                    grey_to(
                        hue(arms * dy.atan2(dx) / TAU + d / (200.0 * size) - turn),
                        sat,
                    )
                })
            }
            Kind::Twinkle => {
                let cell = (16.0 * size).max(4.0) as usize;
                let tt = (t * (0.2 + rate)) as f32;
                let (lit, colours, second) = (share(0), self.number(1), self.tint(0));
                c.paint(|x, y| {
                    let id = (x / cell) as u32 * 7919 + (y / cell) as u32;
                    let local = tt + noise(id);
                    // each star lights for a short, smooth pulse in some of its cycles
                    let on = noise(id ^ (local as u32).wrapping_mul(2654435761)) > 1.0 - lit;
                    let v = if on {
                        (std::f32::consts::PI * local.fract()).sin().powi(4)
                    } else {
                        0.0
                    };
                    let star = match colours {
                        1 if noise(id.wrapping_mul(3)) > 0.5 => second,
                        2 => hue(noise(id.wrapping_mul(5))),
                        _ => a,
                    };
                    mix(b, star, v)
                })
            }
            // four sine waves (across, down, diagonal, round the centre) summed and turned into a
            // hue, or into a place between the two colours
            Kind::Plasma => {
                let tt = (t * (0.2 + 2.0 * rate)) as f32;
                let s = 40.0 * size;
                let two = self.number(0) == 1;
                // the column and row waves once per frame; the diagonal one from them, as
                // sin(a + b) = sin a cos b + cos a sin b; only the round one per pixel
                let cols: [_; WIDTH] = std::array::from_fn(|x| {
                    let u = x as f32 / s;
                    ((u + tt).sin(), (u * 0.7 + tt * 0.5).sin_cos())
                });
                let rows: [_; HEIGHT] = std::array::from_fn(|y| {
                    let v = y as f32 / s;
                    ((v * 1.3 - tt * 0.7).sin(), (v * 0.7).sin_cos())
                });
                c.paint(|x, y| {
                    let ((col, (sa, ca)), (row, (sb, cb))) = (cols[x], rows[y]);
                    let (du, dv) = ((x as f32 - w / 2.0) / s, (y as f32 - h / 2.0) / s);
                    let sum = col
                        + row
                        + sa * cb
                        + ca * sb
                        + ((du * du + dv * dv).sqrt() * 1.5 - tt).sin();
                    if two {
                        mix(b, a, 0.5 + 0.5 * (sum * 0.8 + tt * 0.3).sin())
                    } else {
                        hue(sum / 8.0 + tt * 0.05)
                    }
                })
            }
            // each column's curtain hangs to a height that drifts with smooth noise, brightest at
            // its lower edge and fading upwards, with a quarter glow left below it so every height
            // shows light; the colour wanders between the two colours, over the sky colour
            Kind::Aurora => {
                let tt = (t * (0.1 + rate)) as f32;
                let s = 50.0 * size;
                let (base, sky) = (0.35 + (0.5 - share(0)) * 0.6, self.tint(0));
                // each column's edge, colour and strength once per frame; per pixel only the glow
                let cols: [_; WIDTH] = std::array::from_fn(|x| {
                    let x = x as f32;
                    let edge = h * (base + 0.6 * value_noise(x / s + tt * 0.3, tt * 0.15));
                    let shade = value_noise(x / (s * 0.6) - tt * 0.2, 9.0);
                    (edge, mix(a, b, shade), 0.5 + 0.5 * shade)
                });
                c.paint(|x, y| {
                    let (edge, colour, strength) = cols[x];
                    let d = (edge - y as f32) / (h * 0.7); // 0 at the edge, 1 far above it
                    let glow = if d < 0.0 {
                        (1.0 + d * 3.0).max(0.25)
                    } else {
                        (1.0 - d).max(0.0).powf(1.5)
                    };
                    mix(sky, colour, glow * strength)
                })
            }
            // each column's drop falls at a speed of its own and leaves a fading trail; Size is the
            // spacing of the columns
            Kind::Rain => {
                let col = (8.0 * size).max(3.0) as usize;
                let tt = (t * (0.3 + 1.5 * rate)) as f32;
                let (trail, up) = (h * share(0).max(0.05), self.number(1) == 1);
                // where each column's head is, once per frame
                let heads: [_; WIDTH] = std::array::from_fn(|x| {
                    let id = (x / col) as u32;
                    let fall = 0.6 + noise(id);
                    // the head runs from above the top to below the bottom, then starts over
                    ((tt * fall + noise(id ^ 0x5bd1_e995)) % 1.0) * (h + 2.0 * trail) - trail
                });
                c.paint(|x, y| {
                    let y = if up { h - 1.0 - y as f32 } else { y as f32 };
                    let behind = heads[x] - y;
                    let v = if (0.0..trail).contains(&behind) {
                        1.0 - behind / trail
                    } else {
                        0.0
                    };
                    mix(b, a, v * v)
                })
            }
            // blobs on slow loops; where their fields add up past a level the colour turns from
            // the edge colour to the core colour, over the background
            Kind::Lava => {
                let tt = (t * (0.05 + 0.5 * rate)) as f32;
                let r = 45.0 * size;
                let n = usize::from(self.number(0).clamp(1, 8));
                let mut blobs = [(0.0f32, 0.0f32); 8];
                for (i, blob) in blobs.iter_mut().enumerate() {
                    let k = i as f32 * 1.7;
                    *blob = (
                        w * (0.5 + 0.4 * (tt * (0.7 + 0.13 * k) + k).sin()),
                        h * (0.5 + 0.4 * (tt * (0.5 + 0.11 * k) + 2.0 * k).cos()),
                    );
                }
                let dark = self.tint(0);
                c.paint(|x, y| {
                    let field: f32 = blobs[..n]
                        .iter()
                        .map(|&(bx, by)| {
                            r * r / ((x as f32 - bx).powi(2) + (y as f32 - by).powi(2) + 1.0)
                        })
                        .sum();
                    match field {
                        f if f < 0.6 => mix(dark, b, (f / 0.6).powi(2)),
                        f => mix(b, a, ((f - 0.6) / 0.9).min(1.0)),
                    }
                })
            }
            // heat rises in smooth noise, fading towards the top (Height is how far it climbs),
            // shown from dark through the embers, flame and tip colours
            Kind::Fire => {
                let rise = (t * (0.5 + 2.0 * rate)) as f32;
                let reach = share(0).max(0.1);
                let stops = [[0; 3], self.tint(0), self.tint(1), self.tint(2)];
                c.paint(|x, y| {
                    let from_top = (y as f32 / h - (1.0 - reach)) / reach;
                    let heat =
                        value_noise(x as f32 / (24.0 * size), y as f32 / (16.0 * size) + rise)
                            * from_top.max(0.0).powf(0.7);
                    let v = heat.clamp(0.0, 1.0) * 3.0;
                    let i = (v as usize).min(2);
                    mix(stops[i], stops[i + 1], v - i as f32)
                })
            }
        }
    }
}

/// `c` with its colour kept to `amount` (0 grey, 1 as it is).
fn grey_to(c: Rgb, amount: f32) -> Rgb {
    let grey = (u16::from(c[0]) + u16::from(c[1]) + u16::from(c[2])) / 3;
    mix([grey as u8; 3], c, amount)
}

/// How strong a burst of `length` seconds from a moment stamped `at` (by `clock`) is: rising
/// within a tenth of a second, then easing down to 0 at its end; 0 when it never happened.
fn burst(at: f32, length: f32) -> f32 {
    let age = clock() - at;
    if at > 0.0 && (0.0..length).contains(&age) {
        let left = 1.0 - age / length;
        (age / 0.1).min(1.0) * left * left * (3.0 - 2.0 * left)
    } else {
        0.0
    }
}

/// How far through a moment of `length` seconds stamped `at` (by `clock`) it is, 0 to 1 evenly;
/// none before or after it, or when it never happened.
fn since(at: f32, length: f32) -> Option<f32> {
    let p = (clock() - at) / length;
    (at > 0.0 && (0.0..1.0).contains(&p)).then_some(p)
}

/// Seconds a Dota 2 teleport scroll channels before the hero lands.
const TELEPORT: f32 = 3.0;

/// 0 to 1 and back `hz` times a second.
fn pulse(t: f32, hz: f32) -> f32 {
    0.5 - 0.5 * (TAU * hz * t).cos()
}

/// The ways a bar can fill its box (`Param::Choice` options), in `along` order.
/// Where Rocket League's team colours come from: the game (a club's own colours) or the two
/// set on the effect.
const TEAM_COLOURS: &[&str] = &["From the game", "As set here"];

const FILLS: &[&str] = &[
    "From the left",
    "From the right",
    "From the bottom",
    "From the top",
    "From the middle",
];

/// How far along a bar that fills as `fill` (an index into `FILLS`) the point (u, v) of its box
/// is, 0 where it starts to 1 where it ends.
fn along(u: f32, v: f32, fill: u16) -> f32 {
    match fill {
        1 => 1.0 - u,
        2 => 1.0 - v,
        3 => v,
        4 => (2.0 * u - 1.0).abs(),
        _ => u,
    }
}

/// `n` equal segments along a bar with a dark gap between them: the one at `at` (0 to 1).
fn segment(at: f32, n: usize) -> Option<usize> {
    let at = at * n as f32;
    let i = (at as usize).min(n - 1);
    let f = at - i as f32;
    (f > 0.06 && f < 0.94).then_some(i)
}

/// Draws an effect made of parts over `under`: each part that is on paints inside its own box
/// (`Effect::place`), in the effect's order (`Effect::parts`), the first lowest. `paint(bit, u,
/// v)` gives the part's colour at (u, v) across and down its box (0 to 1) and how much it
/// covers, or none where the parts under it show. Parts are asked from the top down, and none
/// under one that covers a pixel fully is asked about it.
fn draw_parts(
    e: &Effect,
    c: &mut Canvas,
    under: Rgb,
    paint: impl Fn(u8, f32, f32) -> Option<(Rgb, f32)>,
) {
    let (order, count) = e.parts();
    let mut boxes = [(0u8, [0.0f32; 4]); PARTS];
    let mut n = 0;
    for &bit in order[..count].iter().filter(|&&b| e.part_on(b)) {
        boxes[n] = (bit, e.place(bit));
        n += 1;
    }
    c.paint(|x, y| {
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        let mut shown = [([0u8; 3], 0.0f32); PARTS];
        let mut k = 0;
        for &(bit, [bx, by, bw, bh]) in boxes[..n].iter().rev() {
            let (u, v) = ((x - bx) / bw, (y - by) / bh);
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            if let Some(layer) = paint(bit, u, v) {
                shown[k] = layer;
                k += 1;
                if layer.1 >= 1.0 {
                    return shown[..k]
                        .iter()
                        .rev()
                        .fold(under, |px, &(c, a)| mix(px, c, a));
                }
            }
        }
        shown[..k]
            .iter()
            .rev()
            .fold(under, |px, &(c, a)| mix(px, c, a))
    })
}

/// Out of a match: dim in `colour` when every part is on, else dark, so a scene layer under it
/// shows through.
fn idle(e: &Effect, colour: Rgb, c: &mut Canvas) {
    let dim = if e.extra.parts_off == 0 {
        scale(colour, 0.15)
    } else {
        [0; 3]
    };
    c.paint(|_, _| dim)
}

/// How many bands `Audio::bands` has.
pub const BANDS: usize = 16;

/// What the audio input heard last, each 0 to 1: the loudness, three broad bands, and `BANDS`
/// narrow ones from bass to treble, evenly spaced in pitch. All zero while nothing fills it in
/// (no audio effect runs, or silence).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Audio {
    pub level: f32,
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    pub bands: [f32; BANDS],
}

impl Audio {
    fn to_array(self) -> [f32; 4 + BANDS] {
        std::array::from_fn(|i| match i {
            0 => self.level,
            1 => self.bass,
            2 => self.mid,
            3 => self.treble,
            _ => self.bands[i - 4],
        })
    }

    fn from_array(v: [f32; 4 + BANDS]) -> Self {
        Audio {
            level: v[0],
            bass: v[1],
            mid: v[2],
            treble: v[3],
            bands: std::array::from_fn(|i| v[4 + i]),
        }
    }
}

/// Every live input as plain numbers, for a program that draws the effects without running the
/// inputs itself (the window's previews); taken with `inputs` where they run, handed over with
/// `set_inputs`.
/// Bits naming the inputs: sound, the screen, a game, key presses, processor or graphics card, a
/// picture sent to this PC, and while that one runs, a sender connected and its picture read as HDR.
pub mod source {
    pub const AUDIO: u8 = 1;
    pub const SCREEN: u8 = 2;
    pub const GAMES: u8 = 4;
    pub const KEYS: u8 = 8;
    pub const SENSORS: u8 = 16;
    pub const REMOTE: u8 = 32;
    pub const REMOTE_CONNECTED: u8 = 64;
    pub const REMOTE_HDR: u8 = 128;
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Inputs {
    pub audio: [f32; 4 + BANDS],
    pub load: f32,
    pub graphics_load: f32,
    pub graphics_temperature: f32,
    /// Each game's slot of `GAME`, as f32 bits (`VALUES` each).
    pub games: [Vec<u32>; 6],
    /// How long ago each of the last key presses was, in milliseconds, and where the key sits
    /// (packed as in `KEY_AT`).
    pub keys_ago: Vec<(u64, u32)>,
    /// The screen grid as 0x00RRGGBB, row by row; empty while all of it is black.
    pub screen: Vec<u32>,
    /// The grid of a picture sent to this PC, likewise.
    #[serde(default)]
    pub remote: Vec<u32>,
}

/// What the inputs give the effects now.
pub fn inputs() -> Inputs {
    let now = clock_ms();
    let grid = |px: &Grid| -> Vec<u32> {
        let all = px.iter().map(|p| p.load(Relaxed));
        if all.clone().all(|p| p == 0) {
            Vec::new()
        } else {
            all.collect()
        }
    };
    Inputs {
        audio: audio().to_array(),
        load: load(),
        graphics_load: graphics_load(),
        graphics_temperature: graphics_temperature(),
        games: std::array::from_fn(|g| GAME[g].iter().map(|v| v.load(Relaxed)).collect()),
        keys_ago: KEYS
            .iter()
            .zip(&KEY_AT)
            .map(|(k, at)| (k.load(Relaxed), at.load(Relaxed)))
            .filter(|&(t, _)| t != 0)
            .map(|(t, at)| (now.saturating_sub(t), at))
            .collect(),
        screen: grid(&SCREEN_PX),
        remote: grid(&REMOTE_PX),
    }
}

/// Bytes of the input block a user effect gets each frame (`input_block`).
pub const INPUT_BYTES: usize = 4 * (4 + BANDS) + 4 * 5 * BLOCK_VALUES + 3 * SCREEN.0 * SCREEN.1;

/// The games in the input block, in its order.
const BLOCK_GAMES: [Kind; 5] = [
    Kind::CounterStrike,
    Kind::Dota2,
    Kind::League,
    Kind::Forza,
    Kind::RocketLeague,
];

/// What the inputs give now as one block (numbers little-endian f32): the loudness, bass, mid,
/// treble and `BANDS` bands (`Audio`); each of `BLOCK_GAMES` as `VALUES` numbers in `Game`
/// field order (flags 0 or 1, health and mana gliding as the built-in effects show them); then
/// the screen grid row by row, three bytes a cell. No allocation.
fn input_block(out: &mut [u8; INPUT_BYTES]) {
    let numbers = audio().to_array().into_iter().chain(
        BLOCK_GAMES
            .iter()
            .flat_map(|&k| values(&game(k)).into_iter().take(BLOCK_VALUES)),
    );
    let (head, screen) = out.split_at_mut(INPUT_BYTES - 3 * SCREEN.0 * SCREEN.1);
    for (b, v) in head.chunks_exact_mut(4).zip(numbers) {
        b.copy_from_slice(&v.to_le_bytes());
    }
    for (b, px) in screen.chunks_exact_mut(3).zip(&SCREEN_PX) {
        b.copy_from_slice(&px.load(Relaxed).to_be_bytes()[1..]);
    }
}

/// Shows the effects `inputs` taken in another program.
pub fn set_inputs(i: &Inputs) {
    set_audio(Audio::from_array(i.audio));
    set_load(i.load);
    set_graphics_load(i.graphics_load);
    set_graphics_temperature(i.graphics_temperature);
    for (slot, game) in GAME.iter().zip(&i.games) {
        for (s, &v) in slot.iter().zip(game) {
            s.store(v, Relaxed);
        }
    }
    let now = clock_ms();
    for ((k, spot), key) in KEYS
        .iter()
        .zip(&KEY_AT)
        .zip(i.keys_ago.iter().map(Some).chain(std::iter::repeat(None)))
    {
        spot.store(key.map_or(0, |&(_, at)| at), Relaxed);
        k.store(
            key.map_or(0, |&(ago, _)| now.saturating_sub(ago).max(1)),
            Relaxed,
        );
    }
    for (px, grid) in [(&SCREEN_PX, &i.screen), (&REMOTE_PX, &i.remote)] {
        for (slot, &p) in px.iter().zip(grid.iter().chain(std::iter::repeat(&0))) {
            slot.store(p, Relaxed);
        }
    }
}

/// When the last keys went down, in `clock_ms`, oldest overwritten first (0 is none): written by
/// the keys input, read by frames. Which key it was is never known here.
static KEYS: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
/// Where each of `KEYS` sits on the keyboard: across in the high 16 bits, down in the low, as
/// fractions of 65535.
static KEY_AT: [AtomicU32; 16] = [const { AtomicU32::new(0) }; 16];
static NEXT_KEY: AtomicUsize = AtomicUsize::new(0);
static EPOCH: OnceLock<Instant> = OnceLock::new();

/// Milliseconds since the first call, plus one (so 0 never is a time).
fn clock_ms() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// A key went down at `(across, down)` on the keyboard, each 0 to 1 (from any thread; no lock,
/// no allocation).
pub fn key_pressed(across: f32, down: f32) {
    let i = NEXT_KEY.fetch_add(1, Relaxed) % KEYS.len();
    KEY_AT[i].store(pack_spot(across, down), Relaxed);
    KEYS[i].store(clock_ms(), Relaxed);
}

fn pack_spot(across: f32, down: f32) -> u32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 65535.0) as u32;
    q(across) << 16 | q(down)
}

fn unpack_spot(p: u32) -> (f32, f32) {
    ((p >> 16) as f32 / 65535.0, (p & 0xFFFF) as f32 / 65535.0)
}

/// The last `Audio` as f32 bits: written by the audio input's thread, read by every frame.
static AUDIO: [AtomicU32; 4 + BANDS] = [const { AtomicU32::new(0) }; 4 + BANDS];

/// Hands the effects what the audio input heard (from any thread; no lock, no allocation).
pub fn set_audio(a: Audio) {
    for (slot, v) in AUDIO.iter().zip(a.to_array()) {
        slot.store(v.clamp(0.0, 1.0).to_bits(), Relaxed);
    }
    LEVELS.push(a.level.clamp(0.0, 1.0));
}

/// The last readings of one input, `clock_ms` in the high half and the value's f32 bits in the
/// low half, oldest overwritten first (from any thread; no lock, no allocation). The rings
/// effects draw a moment ago from them.
struct History {
    slots: [AtomicU64; 128],
    next: AtomicUsize,
}

impl History {
    const fn new() -> Self {
        History {
            slots: [const { AtomicU64::new(0) }; 128],
            next: AtomicUsize::new(0),
        }
    }

    fn push(&self, v: f32) {
        let reading = (u64::from(clock_ms() as u32) << 32) | u64::from(v.to_bits());
        self.slots[self.next.fetch_add(1, Relaxed) % self.slots.len()].store(reading, Relaxed);
    }

    /// The value over the last `span_ms`, newest first, in `N` equal steps: `now`, then the
    /// highest reading of each step; a step without one takes the newer step's, and before the
    /// oldest reading is 0.
    fn recent<const N: usize>(&self, span_ms: f32, now: f32) -> [f32; N] {
        let (mut out, mut seen, clock) = ([f32::MIN; N], [false; N], clock_ms() as u32);
        let mut oldest = 0;
        for r in &self.slots {
            let r = r.load(Relaxed);
            let age = clock.wrapping_sub((r >> 32) as u32) as f32;
            let step = (age / span_ms * (N - 1) as f32).round() as usize;
            if r != 0 && step < N {
                out[step] = out[step].max(f32::from_bits(r as u32));
                seen[step] = true;
                oldest = oldest.max(step);
            }
        }
        for i in 0..N {
            out[i] = match (seen[i], i) {
                (_, 0) => now,
                (true, _) => out[i],
                (false, i) if i > oldest => 0.0,
                (false, i) => out[i - 1],
            };
        }
        out
    }
}

/// Loudness (about 2.5 s at the audio input's 50 readings a second), processor and graphics
/// load and graphics temperature (about 30 s at 4 and 2 a second).
static LEVELS: History = History::new();
static LOADS: History = History::new();
static GRAPHICS_LOADS: History = History::new();
static TEMPERATURES: History = History::new();

pub fn audio() -> Audio {
    Audio::from_array(std::array::from_fn(|i| {
        f32::from_bits(AUDIO[i].load(Relaxed))
    }))
}

/// How busy the processor is, 0 to 1, as f32 bits: written by the processor input, read by every
/// frame.
static LOAD: AtomicU32 = AtomicU32::new(0);

pub fn set_load(v: f32) {
    LOAD.store(v.clamp(0.0, 1.0).to_bits(), Relaxed);
    LOADS.push(v.clamp(0.0, 1.0));
}

pub fn load() -> f32 {
    f32::from_bits(LOAD.load(Relaxed))
}

/// How busy the graphics card is, 0 to 1, as f32 bits: written by the graphics input.
static GRAPHICS_LOAD: AtomicU32 = AtomicU32::new(0);

pub fn set_graphics_load(v: f32) {
    GRAPHICS_LOAD.store(v.clamp(0.0, 1.0).to_bits(), Relaxed);
    GRAPHICS_LOADS.push(v.clamp(0.0, 1.0));
}

pub fn graphics_load() -> f32 {
    f32::from_bits(GRAPHICS_LOAD.load(Relaxed))
}

/// The graphics card's temperature in °C (0 when unknown), as f32 bits: written by the graphics
/// input.
static GRAPHICS_TEMPERATURE: AtomicU32 = AtomicU32::new(0);

pub fn set_graphics_temperature(celsius: f32) {
    GRAPHICS_TEMPERATURE.store(celsius.to_bits(), Relaxed);
    TEMPERATURES.push(celsius);
}

pub fn graphics_temperature() -> f32 {
    f32::from_bits(GRAPHICS_TEMPERATURE.load(Relaxed))
}

/// What the game reported last about the player, each share 0 to 1: health (the games with
/// health); flash, fire and whether the bomb is planted (Counter-Strike 2); mana, stunned and
/// night (Dota 2, mana also League of Legends); revs from idle to the maximum (Forza); and
/// whether a match or race is on (`live`, else the rest is left alone). Dota 2 also gives the
/// seconds to respawn, buyback, disabled (stunned, silenced or hexed), smoked, the hero level,
/// the ultimate ready, one bit per ability (0 to 5) and item slot (0 to 5) ready, and the
/// player's kills and deaths. Counter-Strike 2 also gives smoked (standing in smoke), the
/// round's kills (`kills`), the player's side (`team`, 1 CT and 2 T) and the round's winner
/// while the round is over (`winner`); League of Legends the level and the hurt, healed and
/// levelled moments.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Game {
    pub live: bool,
    pub health: f32,
    pub flashed: f32,
    pub burning: f32,
    pub planted: bool,
    pub mana: f32,
    pub stunned: bool,
    pub night: bool,
    pub revs: f32,
    pub respawn: f32,
    pub buyback: bool,
    pub disabled: bool,
    pub smoked: bool,
    pub level: f32,
    pub ultimate: bool,
    pub abilities: u8,
    pub items: u8,
    pub kills: f32,
    pub deaths: f32,
    /// Dota 2 moments, as `clock` seconds when they last happened (0: not in this match): the
    /// hero hurt (also the player in Counter-Strike 2), healed, levelled up, the player's kill,
    /// a teleport.
    pub hurt_at: f32,
    pub healed_at: f32,
    pub levelled_at: f32,
    pub killed_at: f32,
    pub teleported_at: f32,
    /// Dota 2 teams, 1 Radiant and 2 Dire (0 none): the player's, and the winner once the match
    /// is decided.
    pub team: f32,
    pub winner: f32,
    /// Dota 2: the seconds to respawn when the hero died, the abilities the hero has (up to 6),
    /// the ultimate's slot plus one (0 none), one bit per item slot holding an item, and the
    /// teleport scroll's cooldown.
    pub respawn_full: f32,
    pub ability_slots: f32,
    pub ultimate_slot: f32,
    pub items_held: u8,
    pub teleport_cooldown: f32,
    /// Dota 2: seconds until each ability (0 to 5) and item slot (6 to 11) is ready again, and
    /// the hero's other states (`Game::SILENCED` and on, as bits); Flight Simulator: the
    /// aircraft's lights and warnings (`Game::NAV` and on).
    pub cooldowns: [f32; 12],
    pub status: u8,
    /// Counter-Strike 2: armour (0 to 1), and when the bomb was planted, defused and exploded
    /// (`clock` seconds, 0 for not this round).
    pub armour: f32,
    pub planted_at: f32,
    pub defused_at: f32,
    pub exploded_at: f32,
    /// Forza: brake and throttle (0 to 1), the gear (0 for reverse), when the gear last
    /// changed, how far the tyres slide past their grip (0 to 1) and the speed in metres a
    /// second. Flight Simulator uses the throttle, the gear for how far it is down (0 to 1) and
    /// the speed for the airspeed in knots.
    pub brake: f32,
    pub throttle: f32,
    pub gear: f32,
    pub shifted_at: f32,
    pub slip: f32,
    pub speed: f32,
    /// Rocket League (`team` and `winner` 1 blue, 2 orange), for the viewed player: boost (0 to
    /// 1), boosting and supersonic (these three only while spectating), overtime, the seconds
    /// left, the goals of the player's team and of the other, the team that last touched the
    /// ball (0 none) and its speed (0 to 1 of its top speed).
    pub boost: f32,
    pub boosting: bool,
    pub supersonic: bool,
    pub overtime: bool,
    pub clock_left: f32,
    pub score: f32,
    pub score_other: f32,
    pub ball_team: f32,
    pub ball_speed: f32,
    /// Rocket League moments (`clock` seconds): the last ball hit with its team, power (0 to 1)
    /// and whether the viewed player hit it; a kickoff countdown and the round starting; the
    /// last goal with its team, power and whether the viewed player scored; a goal replay
    /// running and the ball exploding at its end; a crossbar hit and its power; the viewed
    /// player's last play (`Game::SHOT` and on); the viewed player demolished; the match ending.
    pub hit_at: f32,
    pub hit_team: f32,
    pub hit_power: f32,
    pub hit_mine: bool,
    pub kickoff_at: f32,
    pub round_at: f32,
    pub goal_at: f32,
    pub goal_team: f32,
    pub goal_power: f32,
    pub goal_mine: bool,
    pub replay: bool,
    pub replay_end_at: f32,
    pub crossbar_at: f32,
    pub crossbar_power: f32,
    pub play_at: f32,
    pub play: f32,
    pub demolished_at: f32,
    pub ended_at: f32,
    /// Rocket League: each team's own colour (a club's) as the game sends it, 0xRRGGBB plus
    /// one; 0 none.
    pub blue_colour: f32,
    pub orange_colour: f32,
}

impl Game {
    /// Bits of `Game::status`.
    pub const SILENCED: u8 = 1;
    pub const HEXED: u8 = 2;
    pub const DISARMED: u8 = 4;
    pub const MUTED: u8 = 8;
    pub const MAGIC_IMMUNE: u8 = 16;
    pub const BROKEN: u8 = 32;
    /// Rocket League plays (`Game::play`).
    pub const SHOT: f32 = 1.0;
    pub const SAVE: f32 = 2.0;
    pub const EPIC_SAVE: f32 = 3.0;
    pub const ASSIST: f32 = 4.0;
    pub const DEMOLITION: f32 = 5.0;
    /// Flight Simulator (`Game::status` bits): the navigation lights, beacon, strobes and
    /// landing lights switched on, the stall and overspeed warnings sounding, the aircraft on
    /// the ground, the autopilot on.
    pub const NAV: u8 = 1;
    pub const BEACON: u8 = 2;
    pub const STROBE: u8 = 4;
    pub const LANDING: u8 = 8;
    pub const STALL: u8 = 16;
    pub const OVERSPEED: u8 = 32;
    pub const ON_GROUND: u8 = 64;
    pub const AUTOPILOT: u8 = 128;
}

/// Values in a `Game`: the first `SHARES` are shares and flags, kept to 0 to 1.
pub const VALUES: usize = 83;
/// Values of each game in a user effect's input block: the first ones, in their documented order.
const BLOCK_VALUES: usize = 54;
const SHARES: usize = 9;

/// The last `Game` of each game as f32 bits (the flags as 0 or 1): written by the game inputs,
/// read by frames. One slot per game, so a scene can layer two game effects.
static GAME: [[AtomicU32; VALUES]; 6] = [const { [const { AtomicU32::new(0) }; VALUES] }; 6];

fn slot_index(game: Kind) -> usize {
    match game {
        Kind::Dota2 => 1,
        Kind::League => 2,
        Kind::Forza => 3,
        Kind::RocketLeague => 4,
        Kind::FlightSim => 5,
        _ => 0,
    }
}

fn slot(game: Kind) -> &'static [AtomicU32; VALUES] {
    &GAME[slot_index(game)]
}

/// Values of `Game` that glide from one game post to the next instead of jumping (seconds,
/// eased): health, mana, night (a slow crossfade), the seconds to respawn (counting down
/// evenly between the whole seconds the game sends), two slow trails that bars leave behind
/// (what was just lost or spent) and armour; then states fading in and out (`FADES` on), and
/// a slower lean (Rocket League's possession).
const GLIDES: [(f32, bool); 20] = [
    (0.35, true),
    (0.35, true),
    (3.0, true),
    (1.0, false),
    (0.8, true),
    (0.8, true),
    (0.35, true),
    (0.4, true),
    (0.4, true),
    (0.4, true),
    (0.4, true),
    (0.4, true),
    (0.4, true),
    (0.4, true),
    (0.4, true),
    (0.4, true),
    (0.4, true),
    (0.4, true),
    (0.4, true),
    (0.9, true),
];

/// The first glide used for states fading in and out (`fade`).
const FADES: usize = 7;

/// Per game and glide: the value it glides to, the value it started from and the `clock`
/// second it started, as f32 bits. Written by whichever frame first sees a new value.
static GLIDING: [[[AtomicU32; 3]; GLIDES.len()]; 6] =
    [const { [const { [const { AtomicU32::new(0) }; 3] }; GLIDES.len()] }; 6];

/// Where glide `i` of `game` is now, on its way to `to`.
fn glide(game: Kind, i: usize, to: f32) -> f32 {
    let [target, from, at] = &GLIDING[slot_index(game)][i];
    let (secs, eased) = GLIDES[i];
    let now = clock();
    let at_now = |to: f32| {
        let p = ((now - f32::from_bits(at.load(Relaxed))) / secs).clamp(0.0, 1.0);
        let p = if eased { p * p * (3.0 - 2.0 * p) } else { p };
        let from = f32::from_bits(from.load(Relaxed));
        from + (to - from) * p
    };
    let old = f32::from_bits(target.load(Relaxed));
    if old != to {
        // an even countdown restarts at once when it goes up (a new death)
        let start = if !eased && to > old { to } else { at_now(old) };
        from.store(start.to_bits(), Relaxed);
        at.store(now.to_bits(), Relaxed);
        target.store(to.to_bits(), Relaxed);
    }
    at_now(to)
}

/// Hands the effects `game`'s state (from any thread; no lock, no allocation).
pub fn set_game(game: Kind, g: Game) {
    for (i, (slot, v)) in slot(game).iter().zip(values(&g)).enumerate() {
        slot.store(
            (if i < SHARES { v.clamp(0.0, 1.0) } else { v }).to_bits(),
            Relaxed,
        );
    }
}

/// `g` as the numbers `GAME` keeps, flags as 0 or 1, in `live_state` order.
fn values(g: &Game) -> [f32; VALUES] {
    let flag = |b: bool| if b { 1.0 } else { 0.0 };
    let mut v = [0.0; VALUES];
    v[..31].copy_from_slice(&[
        flag(g.live),
        g.health,
        g.flashed,
        g.burning,
        flag(g.planted),
        g.mana,
        flag(g.stunned),
        flag(g.night),
        g.revs,
        g.respawn,
        flag(g.buyback),
        flag(g.disabled),
        flag(g.smoked),
        g.level,
        flag(g.ultimate),
        f32::from(g.abilities),
        f32::from(g.items),
        g.kills,
        g.deaths,
        g.hurt_at,
        g.healed_at,
        g.levelled_at,
        g.killed_at,
        g.teleported_at,
        g.team,
        g.winner,
        g.respawn_full,
        g.ability_slots,
        g.ultimate_slot,
        f32::from(g.items_held),
        g.teleport_cooldown,
    ]);
    v[31..43].copy_from_slice(&g.cooldowns);
    v[43..54].copy_from_slice(&[
        f32::from(g.status),
        g.armour,
        g.planted_at,
        g.defused_at,
        g.exploded_at,
        g.brake,
        g.throttle,
        g.gear,
        g.shifted_at,
        g.slip,
        g.speed,
    ]);
    v[54..].copy_from_slice(&[
        g.boost,
        flag(g.boosting),
        flag(g.supersonic),
        flag(g.overtime),
        g.clock_left,
        g.score,
        g.score_other,
        g.ball_team,
        g.ball_speed,
        g.hit_at,
        g.hit_team,
        g.hit_power,
        flag(g.hit_mine),
        g.kickoff_at,
        g.round_at,
        g.goal_at,
        g.goal_team,
        g.goal_power,
        flag(g.goal_mine),
        flag(g.replay),
        g.replay_end_at,
        g.crossbar_at,
        g.crossbar_power,
        g.play_at,
        g.play,
        g.demolished_at,
        g.ended_at,
        g.blue_colour,
        g.orange_colour,
    ]);
    v
}

pub fn game(game: Kind) -> Game {
    if let Some(g) = demo_state(game) {
        return g;
    }
    let g = live_state(game);
    if !g.live && SAMPLE.load(Relaxed) {
        return sample(game);
    }
    Game {
        health: glide(game, 0, g.health),
        mana: glide(game, 1, g.mana),
        respawn: glide(game, 3, g.respawn),
        armour: glide(game, 6, g.armour),
        ..g
    }
}

/// The state `game` last sent as it was sent, without gliding (what a game input compares its
/// next post with).
pub fn posted(game: Kind) -> Game {
    live_state(game)
}

/// Whether a game with no match running shows a sample match (`sample_when_idle`).
static SAMPLE: AtomicBool = AtomicBool::new(false);

/// Game effects in this process show a sample match while their game runs none, so a preview
/// shows every part; the devices' own process leaves it off.
pub fn sample_when_idle(on: bool) {
    SAMPLE.store(on, Relaxed);
}

/// A match in progress with something in every part: health and mana partly full, one ability
/// and one item recovering, one item slot empty, armour and two kills, a car under way.
fn sample(game: Kind) -> Game {
    Game {
        live: true,
        health: 0.7,
        mana: 0.55,
        abilities: 0b1101,
        ability_slots: 4.0,
        ultimate_slot: 4.0,
        items: 0b01_1011,
        items_held: 0b01_1111,
        cooldowns: [0.0, 8.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 20.0, 0.0, 0.0, 0.0],
        team: 1.0,
        armour: 0.8,
        kills: if game == Kind::CounterStrike {
            2.0
        } else {
            0.0
        },
        level: 6.0,
        revs: if game == Kind::Forza { 0.6 } else { 0.0 },
        speed: 30.0,
        // the flight's gear down with the navigation lights and beacon on
        gear: if game == Kind::FlightSim { 1.0 } else { 3.0 },
        status: if game == Kind::FlightSim {
            Game::NAV | Game::BEACON
        } else {
            0
        },
        throttle: 0.7,
        score: 2.0,
        score_other: 1.0,
        ball_team: 1.0,
        ball_speed: 0.3,
        clock_left: 150.0,
        ..Game::default()
    }
}

/// The state the game last sent.
fn live_state(game: Kind) -> Game {
    let s = slot(game);
    let v: [f32; VALUES] = std::array::from_fn(|i| f32::from_bits(s[i].load(Relaxed)));
    let on = |i: usize| v[i] > 0.5;
    Game {
        live: on(0),
        health: v[1],
        flashed: v[2],
        burning: v[3],
        planted: on(4),
        mana: v[5],
        stunned: on(6),
        night: on(7),
        revs: v[8],
        respawn: v[9],
        buyback: on(10),
        disabled: on(11),
        smoked: on(12),
        level: v[13],
        ultimate: on(14),
        abilities: v[15] as u8,
        items: v[16] as u8,
        kills: v[17],
        deaths: v[18],
        hurt_at: v[19],
        healed_at: v[20],
        levelled_at: v[21],
        killed_at: v[22],
        teleported_at: v[23],
        team: v[24],
        winner: v[25],
        respawn_full: v[26],
        ability_slots: v[27],
        ultimate_slot: v[28],
        items_held: v[29] as u8,
        teleport_cooldown: v[30],
        cooldowns: std::array::from_fn(|i| v[31 + i]),
        status: v[43] as u8,
        armour: v[44],
        planted_at: v[45],
        defused_at: v[46],
        exploded_at: v[47],
        brake: v[48],
        throttle: v[49],
        gear: v[50],
        shifted_at: v[51],
        slip: v[52],
        speed: v[53],
        boost: v[54],
        boosting: on(55),
        supersonic: on(56),
        overtime: on(57),
        clock_left: v[58],
        score: v[59],
        score_other: v[60],
        ball_team: v[61],
        ball_speed: v[62],
        hit_at: v[63],
        hit_team: v[64],
        hit_power: v[65],
        hit_mine: on(66),
        kickoff_at: v[67],
        round_at: v[68],
        goal_at: v[69],
        goal_team: v[70],
        goal_power: v[71],
        goal_mine: on(72),
        replay: on(73),
        replay_end_at: v[74],
        crossbar_at: v[75],
        crossbar_power: v[76],
        play_at: v[77],
        play: v[78],
        demolished_at: v[79],
        ended_at: v[80],
        blue_colour: v[81],
        orange_colour: v[82],
    }
}

/// The game playing a demo of one of its events (`Kind::events`): its place in `Kind::ALL` plus
/// one (0: none), the event, and the `clock` second it began.
static DEMO: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];

/// Plays one round of `game`'s event `event` (`Kind::events`) in place of the game's own state,
/// or ends the one playing (`None`).
pub fn demo(game: Kind, event: Option<u8>) {
    let id = Kind::ALL
        .iter()
        .position(|&k| k == game)
        .map_or(0, |i| i as u32 + 1);
    DEMO[2].store(clock().max(0.001).to_bits(), Relaxed);
    DEMO[1].store(event.map_or(0, u32::from), Relaxed);
    DEMO[0].store(if event.is_some() { id } else { 0 }, Relaxed);
}

/// Whether a demo of `game`'s events plays now (`demo`).
pub fn demo_playing(game: Kind) -> bool {
    demo_state(game).is_some()
}

/// The state a demo of `game` shows now, while one plays.
fn demo_state(game: Kind) -> Option<Game> {
    let id = DEMO[0].load(Relaxed);
    if id == 0 || Kind::ALL.get(id as usize - 1) != Some(&game) {
        return None;
    }
    let event = DEMO[1].load(Relaxed) as usize;
    let at = f32::from_bits(DEMO[2].load(Relaxed));
    let &(_, length) = game.events().get(event)?;
    let p = (clock() - at) / length;
    if !(0.0..1.0).contains(&p) {
        return None;
    }
    // alive in a match, everything ready, then the event
    let mut g = Game {
        live: true,
        health: 1.0,
        mana: 1.0,
        abilities: 0b1111,
        ability_slots: 4.0,
        ultimate_slot: 4.0,
        items: 0b11_1111,
        items_held: 0b11_1111,
        team: 1.0,
        armour: 1.0,
        revs: 0.5,
        speed: 30.0,
        gear: 3.0,
        ..Game::default()
    };
    let name = game.events()[event].0;
    if game == Kind::RocketLeague {
        rocket_demo(&mut g, name, p, at, length);
        return Some(g);
    }
    match (game, name) {
        // full at first, then the hit
        (_, "Hurt") if p > 0.15 => (g.health, g.hurt_at) = (0.6, at + 0.15 * length),
        (_, "Healed") => (g.health, g.healed_at) = (0.5 + 0.4 * p.min(0.2) * 5.0, at),
        (_, "Low health") => g.health = 0.15,
        (_, "Low mana") => g.mana = 0.1,
        (_, "Level up") => g.levelled_at = at,
        (_, "Kill") => (g.killed_at, g.kills) = (at, 3.0),
        (_, "Armour hit") if p > 0.15 => {
            (g.health, g.armour, g.hurt_at) = (0.85, 0.5, at + 0.15 * length)
        }
        (_, "Cast an ability") => {
            // ability 1 and item 1 recover over 4 s, then are ready again
            let left = (4.0 - p * length).max(0.0);
            (g.cooldowns[0], g.cooldowns[6]) = (left, left);
            if left > 0.0 {
                (g.abilities, g.items) = (g.abilities & !1, g.items & !1);
            }
        }
        (_, "Silenced") => (g.disabled, g.status) = (true, Game::SILENCED),
        (_, "Hexed") => (g.disabled, g.status) = (true, Game::HEXED),
        (_, "Disarmed") => g.status = Game::DISARMED,
        (_, "Broken") => g.status = Game::BROKEN,
        (_, "Ultimate ready") => {
            // the ultimate recovers over 2 s, then is ready
            let left = (2.0 - p * length).max(0.0);
            g.cooldowns[3] = left;
            if left > 0.0 {
                g.abilities &= !0b1000;
            }
        }
        (_, "Magic immune") => g.status = Game::MAGIC_IMMUNE,
        (_, "In a smoke") => g.smoked = true,
        // the last ten seconds of the bomb's forty
        (_, "Bomb planted") => (g.planted, g.planted_at) = (true, at - 30.0),
        (_, "Bomb defused") => g.defused_at = at,
        (_, "Bomb exploded") => g.exploded_at = at,
        (_, "Round won") => g.winner = 1.0,
        (_, "Round lost") => g.winner = 2.0,
        (_, "Gear change") => {
            // a shift halfway: the revs drop and climb again
            g.shifted_at = at + length / 2.0;
            (g.revs, g.gear) = match p < 0.5 {
                true => (0.6 + 0.7 * p, 3.0),
                false => (0.55 + 0.3 * (p - 0.5), 4.0),
            };
        }
        (_, "Hard braking") => (g.brake, g.speed, g.revs) = (1.0, 50.0 * (1.0 - p), 0.6 - 0.5 * p),
        (_, "Sliding") => (g.slip, g.revs, g.throttle) = (0.8, 0.7, 1.0),
        (_, "Teleport") => g.teleported_at = at,
        (_, "Stunned") => (g.stunned, g.disabled) = (true, true),
        (_, "Smoked") => g.smoked = true,
        (_, "Night") => g.night = true,
        (Kind::Dota2, "Death and respawn" | "Buyback ready") => {
            (g.health, g.respawn_full) = (0.0, length);
            g.respawn = length * (1.0 - p);
            g.buyback = name == "Buyback ready";
        }
        (_, "Radiant wins") => g.winner = 1.0,
        (_, "Dire wins") => g.winner = 2.0,
        (_, "Flashed") => g.flashed = 1.0 - p,
        (_, "Burning") => g.burning = 1.0,
        (_, "Death") => g.health = 0.0,
        (_, "Rev to the redline") => (g.revs, g.speed, g.throttle) = (p, 20.0 + 40.0 * p, 1.0),
        (_, "Lights on") => {
            g.status = Game::NAV | Game::BEACON | Game::STROBE | Game::LANDING;
        }
        // the gear travels for most of it, then shows down
        (_, "Gear down") => g.gear = (p * 1.4).min(1.0),
        (_, "Take-off") => (g.throttle, g.speed) = ((p * 3.0).min(1.0), 140.0 * p),
        (_, "Stall warning") => g.status = Game::STALL,
        (_, "Overspeed") => g.status = Game::OVERSPEED,
        _ => {}
    }
    Some(g)
}

/// Rocket League's demo `name` into `g` at `p` of its `length` seconds from `at`: the viewed
/// player on blue, one goal each, the ball with blue, then the event a fifth of a second in.
fn rocket_demo(g: &mut Game, name: &str, p: f32, at: f32, length: f32) {
    (g.health, g.boost, g.team) = (0.0, 0.0, 1.0);
    (g.score, g.score_other, g.ball_team, g.ball_speed) = (1.0, 1.0, 1.0, 0.3);
    g.clock_left = 150.0;
    let soon = at + 0.2;
    match name {
        "Kickoff" => (g.kickoff_at, g.round_at) = (at + 1.0, at + 4.0),
        "Ball hit" => (g.hit_at, g.hit_team, g.hit_power) = (soon, 2.0, 0.6),
        "Your touch" => (g.hit_at, g.hit_team, g.hit_power, g.hit_mine) = (soon, 1.0, 0.9, true),
        "Your team on the ball" => {
            g.ball_team = if p < 0.4 { 2.0 } else { 1.0 };
            g.ball_speed = 0.2 + 0.6 * p;
        }
        "Your shot" => (g.play, g.play_at) = (Game::SHOT, soon),
        "Save" => (g.play, g.play_at) = (Game::SAVE, soon),
        "Epic save" => (g.play, g.play_at) = (Game::EPIC_SAVE, soon),
        "Assist" => (g.play, g.play_at) = (Game::ASSIST, soon),
        "Demolition" => (g.play, g.play_at) = (Game::DEMOLITION, soon),
        "Demolished" => g.demolished_at = soon,
        "Crossbar" => (g.crossbar_at, g.crossbar_power) = (soon, 0.8),
        "Goal for your team" | "Your goal" | "Goal against" => {
            let ours = name != "Goal against";
            (g.goal_at, g.goal_power, g.goal_mine) = (soon, 0.8, name == "Your goal");
            g.goal_team = if ours { 1.0 } else { 2.0 };
            if p > 0.05 {
                *if ours {
                    &mut g.score
                } else {
                    &mut g.score_other
                } = 2.0;
            }
        }
        "Goal replay" => (g.replay, g.goal_team, g.replay_end_at) = (true, 1.0, at + length - 1.0),
        "Last 10 seconds" => g.clock_left = 10.0 - (p * length).floor(),
        "Overtime" => g.overtime = true,
        "Win" => (g.winner, g.ended_at) = (1.0, at),
        "Loss" => (g.winner, g.ended_at) = (2.0, at),
        "Boost (spectating)" => {
            (g.health, g.boost, g.boosting) = (1.0 - 0.9 * p, 1.0 - 0.9 * p, true);
        }
        "Supersonic (spectating)" => {
            (g.health, g.boost, g.boosting, g.supersonic) = (0.7, 0.7, true, true);
        }
        _ => {}
    }
}

/// Nanoseconds added to `clock_base`'s elapsed time to give `effect_time` (`set_effect_time`).
static EFFECT_OFFSET: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

fn clock_base() -> &'static Instant {
    static BASE: OnceLock<Instant> = OnceLock::new();
    BASE.get_or_init(Instant::now)
}

/// Seconds on the effects' clock: the time every effect is drawn at, the same for every device
/// and, once `set_effect_time` has been given the devices' reading, in the window's previews, so
/// a canvas shows the moment the LEDs show.
pub fn effect_time() -> f64 {
    let ns = clock_base().elapsed().as_nanos() as i64 + EFFECT_OFFSET.load(Relaxed);
    ns as f64 / 1e9
}

/// Sets the effects' clock to read `secs` now (the devices' reading, in the window).
pub fn set_effect_time(secs: f64) {
    let ns = (secs * 1e9) as i64 - clock_base().elapsed().as_nanos() as i64;
    EFFECT_OFFSET.store(ns, Relaxed);
}

/// The time game moments are stamped with and measured against: the effects' clock
/// (`effect_time`), so a moment the devices stamped reads the same in the window.
pub fn clock() -> f32 {
    effect_time() as f32
}

/// The screen as a grid of cells (columns, rows), each the average colour under it.
pub const SCREEN: (usize, usize) = (48, 27);

type Grid = [AtomicU32; SCREEN.0 * SCREEN.1];

/// The last screen grid, row by row, as 0x00RRGGBB: written by the screen input, read by frames.
static SCREEN_PX: Grid = [const { AtomicU32::new(0) }; SCREEN.0 * SCREEN.1];
/// The same for a picture sent to this PC.
static REMOTE_PX: Grid = [const { AtomicU32::new(0) }; SCREEN.0 * SCREEN.1];

/// Hands the effects the screen grid, `SCREEN.0 * SCREEN.1` cells row by row (extra cells are
/// ignored; no lock, no allocation).
pub fn set_screen(cells: &[Rgb]) {
    fill(&SCREEN_PX, cells);
}

/// Hands the effects a picture sent to this PC, as `set_screen` does the screen.
pub fn set_remote(cells: &[Rgb]) {
    fill(&REMOTE_PX, cells);
}

fn fill(px: &Grid, cells: &[Rgb]) {
    for (slot, [r, g, b]) in px.iter().zip(cells) {
        slot.store(u32::from_be_bytes([0, *r, *g, *b]), Relaxed);
    }
}

pub use shimmer_canvas::{from_light, to_light};

/// The screen's colour at `x` and `y` (0 to 1), running smoothly from the middle of one cell of
/// the grid to the next.
pub fn screen_at(x: f32, y: f32) -> [f32; 3] {
    grid_at(&SCREEN_PX, x, y)
}

/// That picture's colour there.
pub fn remote_at(x: f32, y: f32) -> [f32; 3] {
    grid_at(&REMOTE_PX, x, y)
}

fn grid_at(px: &Grid, x: f32, y: f32) -> [f32; 3] {
    let spot = |v: f32, n: usize| {
        let v = (v * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        (v as usize, (v as usize + 1).min(n - 1), v.fract())
    };
    let ((x0, x1, fx), (y0, y1, fy)) = (spot(x, SCREEN.0), spot(y, SCREEN.1));
    let cell = |col: usize, row: usize| {
        let [_, r, g, b] = px[row * SCREEN.0 + col].load(Relaxed).to_be_bytes();
        [r, g, b].map(f32::from)
    };
    let (a, b, c, d) = (cell(x0, y0), cell(x1, y0), cell(x0, y1), cell(x1, y1));
    std::array::from_fn(|k| {
        let (top, low) = (a[k] + (b[k] - a[k]) * fx, c[k] + (d[k] - c[k]) * fx);
        top + (low - top) * fy
    })
}

/// Fully saturated colour at hue `h` turns (any real; the fraction counts).
fn hue(h: f32) -> Rgb {
    let h = h.rem_euclid(1.0) * 6.0;
    // channel n: full near its sector, off opposite, linear in between (the HSV hexcone)
    let ch = |n: f32| {
        let k = (n + h) % 6.0;
        ((1.0 - k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    };
    [ch(5.0), ch(3.0), ch(1.0)]
}

fn scale(c: Rgb, v: f32) -> Rgb {
    c.map(|x| (f32::from(x) * v.clamp(0.0, 1.0)).round() as u8)
}

/// Paints `past` (0 to 1, newest first) as rings from `centre`: the centre shows the newest
/// value, the farthest corner the oldest, each between `quiet` (0) and `loud` (1).
fn rings(c: &mut Canvas, past: &[f32; RINGS], loud: Rgb, quiet: Rgb, (cx, cy): (f32, f32)) {
    let (fx, fy) = (cx.max(WIDTH as f32 - cx), cy.max(HEIGHT as f32 - cy));
    let step = (RINGS - 1) as f32 / (fx * fx + fy * fy).sqrt();
    let colours = past.map(|v| mix(quiet, loud, v));
    c.paint(|x, y| {
        let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
        colours[((dx * dx + dy * dy).sqrt() * step)
            .round()
            .min((RINGS - 1) as f32) as usize]
    });
}

/// Steps of history `rings` draws from the centre to the corners.
const RINGS: usize = 48;

fn mix(a: Rgb, b: Rgb, v: f32) -> Rgb {
    let v = v.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * v).round() as u8)
}

/// Between `a` and `b` through the hues in between (the shorter way round), so the middle of
/// red and green is a full yellow instead of a dull mix; brightness and saturation change evenly.
fn blend(a: Rgb, b: Rgb, v: f32) -> Rgb {
    let v = v.clamp(0.0, 1.0);
    let ([ha, sa, va], [hb, sb, vb]) = (hsv(a), hsv(b));
    // a grey end takes the other end's hue
    let (ha, hb) = match (sa > 0.0, sb > 0.0) {
        (false, true) => (hb, hb),
        (true, false) => (ha, ha),
        _ => (ha, hb),
    };
    let d = (hb - ha + 0.5).rem_euclid(1.0) - 0.5;
    let (s, val) = (sa + (sb - sa) * v, va + (vb - va) * v);
    // the full colour at that hue, washed towards white by 1 - s, at brightness val
    hue(ha + d * v).map(|c| ((255.0 - (255.0 - f32::from(c)) * s) * val).round() as u8)
}

/// Hue (turns), saturation and value (0 to 1) of `c`.
fn hsv(c: Rgb) -> [f32; 3] {
    let [r, g, b] = c.map(|x| f32::from(x) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = match () {
        _ if d == 0.0 => 0.0,
        _ if max == r => ((g - b) / d).rem_euclid(6.0),
        _ if max == g => (b - r) / d + 2.0,
        _ => (r - g) / d + 4.0,
    } / 6.0;
    [h, if max > 0.0 { d / max } else { 0.0 }, max]
}

/// How much of the point `at` (0 to 1 along a bar) a bar filled to `level` covers, with a soft
/// edge so the bar's end moves smoothly across an LED instead of jumping from one to the next.
fn cover(at: f32, level: f32) -> Option<f32> {
    let a = ((level - at) / 0.04 + 0.5).clamp(0.0, 1.0);
    (level > 0.0 && a > 0.0).then_some(a)
}

/// A fixed pseudo-random value in 0..1 for `n`.
fn noise(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

/// Smooth 2-D noise in 0..1: random values on a grid, blended in between.
fn value_noise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let at = |dx: f32, dy: f32| {
        noise(
            ((xi + dx) as i32 as u32).wrapping_mul(73_856_093)
                ^ ((yi + dy) as i32 as u32).wrapping_mul(19_349_663),
        )
    };
    let top = at(0.0, 0.0) + (at(1.0, 0.0) - at(0.0, 0.0)) * sx;
    let bottom = at(0.0, 1.0) + (at(1.0, 1.0) - at(0.0, 1.0)) * sx;
    top + (bottom - top) * sy
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held by each test that sets the games' state, which is one for the whole process.
    static GAMES: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn rocket_league_shows_a_clubs_own_colour_unless_the_effects_are_chosen() {
        let _turn = GAMES.lock();
        let mut e = Kind::RocketLeague.defaults();
        let mut c = Canvas::default();
        let red = 0xFF_0000 as f32 + 1.0;
        let g = Game {
            live: true,
            team: 1.0,
            blue_colour: red,
            ..Default::default()
        };
        set_game(Kind::RocketLeague, g);
        let left = |e: &Effect, c: &mut Canvas| {
            e.render(1.0, c);
            c.px[HEIGHT / 2 * WIDTH + 4]
        };
        let club = left(&e, &mut c);
        assert!(club[0] > club[2], "the club's red on your side: {club:?}");
        e.extra.numbers[1] = 1;
        let own = left(&e, &mut c);
        assert!(own[2] > own[0], "the effect's blue: {own:?}");
        set_game(Kind::RocketLeague, Game::default());
    }

    #[test]
    fn the_effect_clock_takes_another_reading_and_runs_on_from_it() {
        // a millisecond on, so the tests running beside it see no jump
        let to = effect_time() + 0.001;
        set_effect_time(to);
        let first = effect_time();
        assert!((first - to).abs() < 0.01, "{first} for {to}");
        std::thread::sleep(std::time::Duration::from_millis(50));
        let later = effect_time() - first;
        assert!((0.04..0.2).contains(&later), "runs on: {later}");
    }

    #[global_allocator]
    static A: shimmer_diag::CountingAlloc = shimmer_diag::CountingAlloc;

    #[test]
    fn colours_blend_through_hue_and_values_glide() {
        let half = blend([255, 0, 0], [0, 255, 0], 0.5);
        assert!(half[0] > 240 && half[1] > 240 && half[2] < 10, "{half:?}");
        assert_eq!(blend([10, 20, 90], [10, 20, 90], 0.3), [10, 20, 90]);
        assert_eq!(cover(0.5, 0.0), None);
        assert_eq!((cover(0.2, 0.5), cover(0.9, 0.5)), (Some(1.0), None));
        // League's night glide is used by nothing else
        glide(Kind::League, 2, 0.0);
        assert!(glide(Kind::League, 2, 1.0) < 0.01, "starts where it was");
        std::thread::sleep(std::time::Duration::from_millis(300));
        let now = glide(Kind::League, 2, 1.0);
        assert!(now > 0.0 && now < 0.2, "eases in over 3 s: {now}");
    }

    #[test]
    fn item_slots_follow_the_fill_direction_and_the_sample_has_every_part() {
        let mut e = Kind::Dota2.defaults();
        // Items sit in [0, 163, 320, 37]: six slots from the left, then from the bottom
        let (cells, ult) = e.slots(3);
        assert_eq!((cells.len(), ult), (6, 0));
        assert!(
            (cells[1].1[0] - 320.0 / 6.0).abs() < 1e-3 && cells[1].1[2..] == [320.0 / 6.0, 37.0]
        );
        e.extra.numbers[3] = 2;
        assert_eq!(
            e.slots(3).0[0].1,
            [0.0, 163.0 + 37.0 * 5.0 / 6.0, 320.0, 37.0 / 6.0]
        );
        // from the middle, each slot is two halves
        e.extra.numbers[3] = 4;
        assert_eq!(e.slots(3).0.len(), 12);
        assert!(e.slots(0).0.is_empty(), "health has no slots");
        let s = sample(Kind::Dota2);
        assert!(s.live && s.health < 1.0 && s.abilities != 0b1111 && s.items != 0b11_1111);
    }

    #[test]
    fn the_screen_effect_shows_the_screen_or_a_picture_sent_as_chosen() {
        let _turn = GAMES.lock();
        set_screen(&[[10, 20, 30]; SCREEN.0 * SCREEN.1]);
        set_remote(&[[90, 80, 70]; SCREEN.0 * SCREEN.1]);
        let (mut e, mut c) = (Kind::Screen.defaults(), Canvas::default());
        e.render(0.0, &mut c);
        assert_eq!(c.px[0], [10, 20, 30]);
        assert!(!e.sees_remote());
        e.extra.numbers[1] = 1;
        e.render(0.0, &mut c);
        assert_eq!(c.px[0], [90, 80, 70]);
        set_remote(&[[0; 3]; SCREEN.0 * SCREEN.1]);
    }

    #[test]
    fn hue_wheel_hits_the_primaries() {
        assert_eq!(hue(0.0), [255, 0, 0]);
        assert_eq!(hue(1.0 / 3.0), [0, 255, 0]);
        assert_eq!(hue(2.0 / 3.0), [0, 0, 255]);
        assert_eq!(hue(1.0 / 6.0), [255, 255, 0]);
        assert_eq!(hue(-1.0 / 3.0), [0, 0, 255]);
    }

    #[test]
    fn rings_show_the_value_now_at_the_centre_and_earlier_ones_farther_out() {
        // a history of its own: the shared ones are written by the other test at the same time
        let h = History::new();
        h.push(1.0);
        let past = h.recent::<RINGS>(200.0, 1.0);
        assert_eq!(
            (past[0], past[RINGS - 1]),
            (1.0, 0.0),
            "before the first reading: nothing"
        );
        let mut c = Canvas::default();
        rings(
            &mut c,
            &past,
            [255, 0, 0],
            [0, 0, 255],
            (WIDTH as f32 / 2.0, HEIGHT as f32 / 2.0),
        );
        assert_eq!(
            (c.px[(HEIGHT / 2) * WIDTH + WIDTH / 2], c.px[0]),
            ([255, 0, 0], [0, 0, 255])
        );
    }

    #[test]
    fn every_effect_draws_without_allocating_and_moves_with_time() {
        let _turn = GAMES.lock();
        let mut c = Canvas::default();
        // user effects come from files: their own test in `user` draws them
        for (n, &kind) in Kind::ALL[..Kind::ALL.len() - 1].iter().enumerate() {
            let e = kind.defaults();
            set_audio(Audio::default());
            set_load(0.0);
            set_graphics_load(0.0);
            set_graphics_temperature(0.0);
            set_screen(&[[0; 3]; SCREEN.0 * SCREEN.1]);
            for g in [
                Kind::CounterStrike,
                Kind::Dota2,
                Kind::League,
                Kind::Forza,
                Kind::RocketLeague,
                Kind::FlightSim,
            ] {
                set_game(g, Game::default());
            }
            e.render(0.0, &mut c);
            let first = c.px.to_vec();
            // the audio, screen, processor and game effects move with what they hear, see and measure
            set_load(0.7);
            set_graphics_load(0.7);
            set_graphics_temperature(70.0);
            set_time_of_day(40_000 + 7 * n as u32);
            // a new spot each time: earlier rings may still be at their first size
            key_pressed(0.05 + 0.03 * n as f32, 0.6);
            set_audio(Audio {
                level: 0.6,
                bass: 0.8,
                mid: 0.4,
                treble: 0.2,
                bands: std::array::from_fn(|i| i as f32 / BANDS as f32),
            });
            set_screen(&[[200, 40, 90]; SCREEN.0 * SCREEN.1]);
            for g in [
                Kind::CounterStrike,
                Kind::Dota2,
                Kind::League,
                Kind::Forza,
                Kind::RocketLeague,
                Kind::FlightSim,
            ] {
                let state = Game {
                    live: true,
                    health: 0.6,
                    flashed: 0.2,
                    burning: 0.5,
                    planted: true,
                    mana: 0.4,
                    stunned: true,
                    night: true,
                    revs: 0.95,
                    level: 17.0,
                    abilities: 0b10_1001,
                    items: 0b11,
                    kills: 3.0,
                    killed_at: clock().max(0.01),
                    respawn_full: 60.0,
                    ability_slots: 4.0,
                    ultimate_slot: 4.0,
                    items_held: 0b111,
                    // the flight's beacon turns
                    status: if g == Kind::FlightSim {
                        Game::BEACON
                    } else {
                        0
                    },
                    ..Game::default()
                };
                set_game(g, state);
                let (health, mana, respawn) = (state.health, state.mana, state.respawn);
                let gliding = Game {
                    health,
                    mana,
                    respawn,
                    ..game(g)
                };
                assert_eq!(gliding, state, "the counts and bits come back as given");
            }
            let before = shimmer_diag::allocations();
            e.render(0.3, &mut c);
            assert_eq!(shimmer_diag::allocations(), before, "{kind:?} allocated");
            let lit = c.px.iter().any(|p| *p != [0; 3]);
            assert!(lit, "{kind:?} drew nothing");
            if kind != Kind::Solid {
                assert_ne!(first, c.px.to_vec(), "{kind:?} did not move");
            }
        }
        // a demo plays an event in place of the game's state, then gives it back
        let death = Kind::Dota2
            .events()
            .iter()
            .position(|e| e.0 == "Death and respawn");
        demo(Kind::Dota2, death.map(|i| i as u8));
        assert!(game(Kind::Dota2).live && game(Kind::Dota2).respawn > 0.0);
        demo(Kind::Dota2, None);
        assert_eq!(game(Kind::Dota2).respawn, 0.0);
        // the inputs survive a trip to another program
        let taken = inputs();
        assert!(!taken.screen.is_empty() && !taken.keys_ago.is_empty() && taken.games[1][0] != 0);
        set_inputs(&Inputs::default());
        assert_eq!(audio(), Audio::default());
        set_inputs(&taken);
        let back = inputs();
        assert_eq!(
            (back.audio, &back.games, &back.screen, back.keys_ago.len()),
            (
                taken.audio,
                &taken.games,
                &taken.screen,
                taken.keys_ago.len()
            )
        );
        // a key keeps its spot across the trip (only its age moves with the clocks)
        let spots = |i: &Inputs| i.keys_ago.iter().map(|&(_, at)| at).collect::<Vec<_>>();
        assert_eq!(spots(&back), spots(&taken));
        assert_eq!(
            unpack_spot(pack_spot(0.3, 0.6)).0.mul_add(10.0, 0.5) as u32,
            3
        );
    }

    #[test]
    fn each_part_keeps_its_own_box_and_older_files_get_the_kind_defaults() {
        // mana alone stays where it sits among the others, and a moved copy moves alone
        let mut mana = Kind::Dota2.defaults();
        mana.extra.parts_off = 0xFFFF & !(1 << 1);
        assert_eq!(mana.place(1), [0.0, 75.0, 320.0, 38.0]);
        let mut moved = mana;
        moved.extra.places[1] = [10, 20, 50, 30];
        assert_eq!(
            (moved.place(1), mana.place(1)[0]),
            ([10.0, 20.0, 50.0, 30.0], 0.0)
        );
        let mut c = Canvas::default();
        draw_parts(&moved, &mut c, [0; 3], |_, _, _| Some(([255; 3], 1.0)));
        moved.move_part(5, true);
        assert_eq!(moved.parts().0[..3], [0, 5, 1], "day and night one step up");
        moved.move_part(11, true);
        assert_eq!(moved.parts().0[11], 11, "the top one stays");
        assert_eq!(c.px[25 * WIDTH + 15], [255; 3], "inside its box");
        assert_eq!(c.px[90 * WIDTH + 100], [0; 3], "its own place, now empty");
        assert_eq!((along(0.25, 0.0, 4), along(0.0, 0.25, 2)), (0.5, 0.75));
        let old: Effect = serde_json::from_str(
            r#"{"kind":"DotaMana","speed":40,"size":50,"colour":[1,2,3],"colour2":[4,5,6]}"#,
        )
        .unwrap();
        assert_eq!(old.kind, Kind::Dota2);
        assert_eq!(old.extra, Kind::Dota2.defaults().extra);
        // saved with fewer colours: those kept, the rest the kind's own
        let partial: Effect = serde_json::from_str(
            r#"{"kind":"Dota2","speed":40,"size":50,"colour":[1,2,3],"colour2":[4,5,6],
                "extra":{"numbers":[2],"colours":[[9,9,9]],"parts_off":4}}"#,
        )
        .unwrap();
        let own = Kind::Dota2.defaults();
        assert_eq!(
            (
                partial.number(0),
                partial.number(1),
                partial.tint(0),
                partial.tint(20)
            ),
            (2, own.number(1), [9, 9, 9], own.tint(20))
        );
        assert_eq!(partial.extra.parts_off, 4);
        assert!((0..8).all(|bit| old.part_on(bit)));
        assert_eq!(old.tint(14), [40, 220, 120]);
    }
}
