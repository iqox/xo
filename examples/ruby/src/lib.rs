#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use xo_server::api::{
    Click, Control, CustomBlock, CustomItem, Module, PlayerId, Setup, SetupError,
};

const LAMP: &str = "ruby:lamp";
const LIT: &str = "ruby:lit";

pub struct Ruby;

#[must_use]
pub fn module() -> Ruby {
    Ruby
}

impl Module for Ruby {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.pack(include_bytes!("../ruby.mcpack"))?;
        setup.require_packs();
        setup.item(
            CustomItem::new("ruby:gem")
                .name("Ruby")
                .icon("ruby_gem")
                .max_stack(16),
        )?;
        setup.block(
            CustomBlock::new("ruby:block")
                .name("Block of Ruby")
                .texture("ruby_block")
                .seconds_to_break(3.0),
        )?;
        setup.block(
            CustomBlock::new(LAMP)
                .name("Ruby Lamp")
                .texture("ruby_lamp")
                .seconds_to_break(0.5)
                .property(LIT, [false, true])
                .when(LIT, true, |look| look.light(15).texture("ruby_lamp_lit")),
        )
    }

    fn clicked(&mut self, level: &mut Control<'_, Self>, _: PlayerId, click: Click) {
        let Some(position) = click.block else {
            return;
        };
        if level.terrain().name_at(position) != Some(LAMP) {
            return;
        }
        let switched = level.terrain().block(position).and_then(|lamp| {
            let lit = level.block_property(lamp, LIT)?;
            level.with_block_property(lamp, LIT, 1 - lit)
        });
        if let Some(switched) = switched {
            let _ = level.set_block(position, switched);
        }
    }
}
