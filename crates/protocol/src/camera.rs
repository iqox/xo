use xo_binary::Writer;

use crate::error::ProtocolError;
use crate::item::write_len;

pub const MIN_CURVED_SPLINE_POINTS: usize = 4;
pub const MIN_STRAIGHT_SPLINE_POINTS: usize = 3;
pub const MAX_SPLINE_POINTS: usize = 1_024;

pub const INPUT_LOCK_CAMERA: u32 = 1 << 1;
pub const INPUT_LOCK_MOVEMENT: u32 = 1 << 2;
pub const INPUT_LOCK_LATERAL_MOVEMENT: u32 = 1 << 4;
pub const INPUT_LOCK_SNEAK: u32 = 1 << 5;
pub const INPUT_LOCK_JUMP: u32 = 1 << 6;
pub const INPUT_LOCK_MOUNT: u32 = 1 << 7;
pub const INPUT_LOCK_DISMOUNT: u32 = 1 << 8;
pub const INPUT_LOCK_FORWARD: u32 = 1 << 9;
pub const INPUT_LOCK_BACKWARD: u32 = 1 << 10;
pub const INPUT_LOCK_LEFT: u32 = 1 << 11;
pub const INPUT_LOCK_RIGHT: u32 = 1 << 12;

const OPTIONS_LEFT_OUT: usize = 15;
const SPLINE_CURVED: u8 = 0;
const SPLINE_STRAIGHT: u8 = 1;
const SHAKE_ADD: u8 = 0;
const SHAKE_STOP: u8 = 1;

const EASING_NAMES: [&str; 32] = [
    "linear",
    "spring",
    "in_quad",
    "out_quad",
    "in_out_quad",
    "in_cubic",
    "out_cubic",
    "in_out_cubic",
    "in_quart",
    "out_quart",
    "in_out_quart",
    "in_quint",
    "out_quint",
    "in_out_quint",
    "in_sine",
    "out_sine",
    "in_out_sine",
    "in_expo",
    "out_expo",
    "in_out_expo",
    "in_circ",
    "out_circ",
    "in_out_circ",
    "in_bounce",
    "out_bounce",
    "in_out_bounce",
    "in_back",
    "out_back",
    "in_out_back",
    "in_elastic",
    "out_elastic",
    "in_out_elastic",
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum Easing {
    #[default]
    Linear,
    Spring,
    InQuad,
    OutQuad,
    InOutQuad,
    InCubic,
    OutCubic,
    InOutCubic,
    InQuart,
    OutQuart,
    InOutQuart,
    InQuint,
    OutQuint,
    InOutQuint,
    InSine,
    OutSine,
    InOutSine,
    InExpo,
    OutExpo,
    InOutExpo,
    InCirc,
    OutCirc,
    InOutCirc,
    InBounce,
    OutBounce,
    InOutBounce,
    InBack,
    OutBack,
    InOutBack,
    InElastic,
    OutElastic,
    InOutElastic,
}

impl Easing {
    #[must_use]
    pub const fn to_wire(self) -> u8 {
        self as u8
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        EASING_NAMES[self as usize]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraPreset {
    pub name: &'static str,
    pub position: Option<[f32; 3]>,
    pub rotation: Option<[f32; 2]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraSet {
    pub preset: u32,
    pub ease: Option<(Easing, f32)>,
    pub position: Option<[f32; 3]>,
    pub rotation: Option<[f32; 2]>,
    pub facing: Option<[f32; 3]>,
    pub view_offset: Option<[f32; 2]>,
    pub entity_offset: Option<[f32; 3]>,
    pub is_default: Option<bool>,
    pub ignores_starting_values: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraFade {
    pub times: Option<[f32; 3]>,
    pub colour: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraTarget {
    pub centre_offset: Option<[f32; 3]>,
    pub unique_id: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraFieldOfView {
    pub degrees: f32,
    pub seconds: f32,
    pub easing: Easing,
    pub clears: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraSplinePoint {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub progress: f32,
    pub seconds: f32,
    pub easing: Easing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CameraSpline {
    pub is_curved: bool,
    pub seconds: f32,
    pub points: Vec<CameraSplinePoint>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CameraInstruction {
    pub set: Option<CameraSet>,
    pub clear: Option<bool>,
    pub fade: Option<CameraFade>,
    pub target: Option<CameraTarget>,
    pub remove_target: Option<bool>,
    pub field_of_view: Option<CameraFieldOfView>,
    pub spline: Option<CameraSpline>,
    pub attach_to: Option<i64>,
    pub detach: Option<bool>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShakeKind {
    Positional,
    Rotational,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraShake {
    Add {
        intensity: f32,
        seconds: f32,
        kind: ShakeKind,
    },
    Stop,
}

fn write_option<'a, T>(
    writer: &mut Writer<'a>,
    value: Option<T>,
    write: impl FnOnce(&mut Writer<'a>, T),
) {
    writer.write_bool(value.is_some());
    if let Some(value) = value {
        write(writer, value);
    }
}

fn write_floats<const N: usize>(writer: &mut Writer<'_>, values: [f32; N]) {
    for value in values {
        writer.write_f32_le(value);
    }
}

pub(crate) fn write_camera_presets(
    writer: &mut Writer<'_>,
    presets: &[CameraPreset],
) -> Result<(), ProtocolError> {
    write_len(writer, presets.len())?;
    for preset in presets {
        writer.write_str(preset.name)?;
        writer.write_str("")?;
        for axis in 0..3 {
            let place = preset.position.map(|position| [position[axis]]);
            write_option(writer, place, write_floats);
        }
        for axis in 0..2 {
            let angle = preset.rotation.map(|rotation| [rotation[axis]]);
            write_option(writer, angle, write_floats);
        }
        for _ in 0..OPTIONS_LEFT_OUT {
            writer.write_bool(false);
        }
        writer.write_bool(false);
        writer.write_bool(false);
    }
    Ok(())
}

pub(crate) fn write_camera_instruction(
    writer: &mut Writer<'_>,
    instruction: &CameraInstruction,
) -> Result<(), ProtocolError> {
    write_option(writer, instruction.set, write_set);
    write_option(writer, instruction.clear, Writer::write_bool);
    write_option(writer, instruction.fade, |writer, fade| {
        write_option(writer, fade.times, write_floats);
        write_option(writer, fade.colour, write_floats);
    });
    write_option(writer, instruction.target, |writer, target| {
        write_option(writer, target.centre_offset, write_floats);
        writer.write_i64_le(target.unique_id);
    });
    write_option(writer, instruction.remove_target, Writer::write_bool);
    writer.write_bool(instruction.field_of_view.is_some());
    if let Some(view) = instruction.field_of_view {
        write_floats(writer, [view.degrees, view.seconds]);
        writer.write_str(view.easing.name())?;
        writer.write_bool(view.clears);
    }
    writer.write_bool(instruction.spline.is_some());
    if let Some(spline) = &instruction.spline {
        write_spline(writer, spline)?;
    }
    write_option(writer, instruction.attach_to, Writer::write_i64_le);
    write_option(writer, instruction.detach, Writer::write_bool);
    Ok(())
}

fn write_set(writer: &mut Writer<'_>, set: CameraSet) {
    writer.write_u32_le(set.preset);
    write_option(writer, set.ease, |writer, (easing, seconds)| {
        writer.write_u8(easing.to_wire());
        writer.write_f32_le(seconds);
    });
    write_option(writer, set.position, write_floats);
    write_option(writer, set.rotation, write_floats);
    write_option(writer, set.facing, write_floats);
    write_option(writer, set.view_offset, write_floats);
    write_option(writer, set.entity_offset, write_floats);
    write_option(writer, set.is_default, Writer::write_bool);
    writer.write_bool(set.ignores_starting_values);
}

fn write_spline(writer: &mut Writer<'_>, spline: &CameraSpline) -> Result<(), ProtocolError> {
    let (kind, fewest) = if spline.is_curved {
        (SPLINE_CURVED, MIN_CURVED_SPLINE_POINTS)
    } else {
        (SPLINE_STRAIGHT, MIN_STRAIGHT_SPLINE_POINTS)
    };
    let len = spline.points.len();
    if !(fewest..=MAX_SPLINE_POINTS).contains(&len) {
        return Err(ProtocolError::InvalidSpline(len));
    }
    writer.write_f32_le(spline.seconds);
    writer.write_u8(kind);
    write_len(writer, len)?;
    for point in &spline.points {
        write_floats(writer, point.position);
    }
    write_len(writer, len)?;
    for point in &spline.points {
        write_floats(writer, [point.progress, point.seconds]);
        writer.write_str(point.easing.name())?;
    }
    write_len(writer, len)?;
    for point in &spline.points {
        write_floats(writer, point.rotation);
        writer.write_f32_le(point.seconds);
        writer.write_str(point.easing.name())?;
    }
    writer.write_str("")?;
    writer.write_bool(false);
    Ok(())
}

pub(crate) fn write_camera_shake(writer: &mut Writer<'_>, shake: &CameraShake) {
    let (size, kind, action) = match *shake {
        CameraShake::Add {
            intensity,
            seconds,
            kind,
        } => ([intensity, seconds], kind, SHAKE_ADD),
        CameraShake::Stop => ([0.0; 2], ShakeKind::Positional, SHAKE_STOP),
    };
    write_floats(writer, size);
    writer.write_u8(kind as u8);
    writer.write_u8(action);
}
