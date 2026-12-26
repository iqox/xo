use xo::*;

const LAMP: &str = "ruby:lamp";
const LIT: &str = "ruby:lit";

resource_pack!("../../ruby/ruby.mcpack");

#[event]
fn prepare() {
    add_item(
        CustomItem::new("ruby:gem")
            .name("Ruby")
            .icon("ruby_gem")
            .max_stack(16),
    );
    add_block(
        CustomBlock::new("ruby:block")
            .name("Block of Ruby")
            .texture("ruby_block")
            .seconds_to_break(3.0),
    );
    add_block(
        CustomBlock::new(LAMP)
            .name("Ruby Lamp")
            .texture("ruby_lamp")
            .seconds_to_break(0.5)
            .property(LIT, [false, true])
            .when(LIT, true, |look| look.light(15).texture("ruby_lamp_lit")),
    );
}

#[event]
fn click_block(block: Block) -> Answer {
    if block.is(LAMP)
        && let Some(is_lit) = block.flag(LIT)
    {
        set_block(block.position(), block.with(LIT, !is_lit));
    }
    allow()
}
