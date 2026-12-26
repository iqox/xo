use xo::*;

#[derive(Default)]
struct Countdown {
    left: u8,
    timer: Option<Timer>,
}

#[command("Counts down for everyone")]
fn countdown(from: u8, countdown: &mut Countdown) -> Result<(), &'static str> {
    if countdown.timer.is_some() {
        return Err("It is already counting");
    }
    countdown.left = from;
    countdown.timer = Some(every(seconds(1), count));
    Ok(())
}

fn count(countdown: &mut Countdown) {
    if countdown.left > 0 {
        broadcast(countdown.left.to_string());
        countdown.left -= 1;
        return;
    }
    broadcast("Go!");
    if let Some(timer) = countdown.timer.take() {
        timer.cancel();
    }
}
