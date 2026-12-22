pub const MAX_CHAT_CHARACTERS: usize = 512;
pub const CHAT_BURST: u32 = 5;
pub const CHAT_PER_SECOND: u32 = 1;
pub const COMMAND_BURST: u32 = 10;
pub const COMMANDS_PER_SECOND: u32 = 2;

const FORMATTING_MARK: char = '§';

#[must_use]
pub fn clean_message(message: &str) -> String {
    let mut cleaned = String::with_capacity(message.len());
    let mut letters = message.chars();
    while let Some(letter) = letters.next() {
        match letter {
            FORMATTING_MARK => {
                letters.next();
            }
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
            _ if letter.is_control() || letter.is_whitespace() => cleaned.push(' '),
            _ => cleaned.push(letter),
        }
    }
    cleaned.trim().to_owned()
}
