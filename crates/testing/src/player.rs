use serde_json::Value;
use xo_player::{
    CREATED_OUTPUT_SLOT, HOTBAR_SLOTS, PlaySession, PlayerId, PlayerInventory, clean_message,
};
use xo_protocol::{
    AuthoredText, BLOCK_ACTION_START_BREAK, BlockAction, CONTAINER_COMBINED_HOTBAR_AND_INVENTORY,
    CONTAINER_CRAFTING_INPUT, CONTAINER_CREATED_OUTPUT, CONTAINER_CURSOR, CONTAINER_LEVEL_ENTITY,
    CONTAINER_TYPE_CHEST, CommandOrigin, CommandRequest, ContainerClose, FormAnswer, FormResponse,
    GamePacket, HeldItem, INTERACT_OPEN_INVENTORY, Interact, InventoryTransaction, ItemDrop,
    ItemStack, MobEquipment, PLAYER_ACTION_RESPAWN, PLAYER_EYE_HEIGHT, PlayerAction,
    PlayerAuthInput, RESPAWN_CLIENT_READY, Respawn, SlotRef, StackAction, StackOutcome,
    StackRequest, Text, USE_ITEM_CLICK_AIR, USE_ITEM_CLICK_BLOCK, UseItem,
};

use crate::server::{SPAWN, TestServer};

const FACE_UP: u8 = 1;
const PREDICTED_SUCCESS: u8 = 1;
const PLAYER_INPUT: u8 = 1;
const LONGEST_STEP: f32 = 4.0;
const LARGE_GRID: u8 = 32;
const ANY_WINDOW: u8 = 0xff;

impl TestServer {
    #[must_use]
    pub fn form(&self, id: PlayerId) -> Option<Value> {
        serde_json::from_str(&self.level_of(id).open_form(id)?.json).ok()
    }

    pub fn press_button(&mut self, id: PlayerId, text: &str) -> bool {
        let Some(form) = self.form(id) else {
            return false;
        };
        let answer = if form["type"] == "modal" {
            let labels = [&form["button1"], &form["button2"]];
            labels
                .iter()
                .position(|label| **label == text)
                .map(|index| (index == 0).to_string())
        } else {
            let elements = form["elements"].as_array().into_iter().flatten();
            let mut buttons = elements.filter(|element| element["type"] == "button");
            buttons
                .position(|button| button["text"] == text)
                .map(|index| index.to_string())
        };
        let is_found = answer.is_some();
        if let Some(answer) = answer {
            self.answer_form(id, &answer);
        }
        is_found
    }

    pub fn answer_form(&mut self, id: PlayerId, json: &str) {
        self.respond(id, FormAnswer::Submitted(json.to_owned()));
    }

    pub fn close_form(&mut self, id: PlayerId) {
        self.respond(id, FormAnswer::Closed);
    }

    #[must_use]
    pub fn chest_item(&self, id: PlayerId, slot: usize) -> Option<&ItemStack> {
        let (_, items) = self.player(id)?.chest_menu()?;
        let stack = &items.get(slot)?.stack;
        (stack.count > 0).then_some(stack)
    }

    pub fn click_chest(&mut self, id: PlayerId, slot: u8) {
        let menu = self.player(id).and_then(PlaySession::chest_menu);
        let clicked = menu.and_then(|(_, items)| items.get(usize::from(slot)));
        let Some(stack_id) = clicked.map(|item| item.stack_id) else {
            return;
        };
        let source = SlotRef {
            container: CONTAINER_LEVEL_ENTITY,
            dynamic_id: None,
            slot,
            stack_id,
        };
        let destination = SlotRef {
            container: CONTAINER_CURSOR,
            dynamic_id: None,
            slot: 0,
            stack_id: 0,
        };
        let request = StackRequest {
            id: -1,
            actions: vec![StackAction::Take {
                count: 1,
                source,
                destination,
            }],
        };
        self.send(id, GamePacket::ItemStackRequest(vec![request]));
    }

    pub fn close_chest(&mut self, id: PlayerId) {
        let opened = self.player(id).and_then(PlaySession::menu_window);
        if let Some(window) = opened {
            let close = ContainerClose {
                window,
                container_type: CONTAINER_TYPE_CHEST,
                server_side: false,
            };
            self.send(id, GamePacket::ContainerClose(close));
        }
    }

    pub fn open_inventory(&mut self, id: PlayerId) {
        let interact = Interact {
            action: INTERACT_OPEN_INVENTORY,
            target_runtime_id: id,
            position: None,
        };
        self.send(id, GamePacket::Interact(interact));
    }

    pub fn close_window(&mut self, id: PlayerId) {
        let close = ContainerClose {
            window: ANY_WINDOW,
            container_type: CONTAINER_TYPE_CHEST,
            server_side: false,
        };
        self.send(id, GamePacket::ContainerClose(close));
    }

    pub fn move_items(&mut self, id: PlayerId, actions: Vec<StackAction>) -> bool {
        self.last_request -= 2;
        let request = StackRequest {
            id: self.last_request,
            actions,
        };
        self.send_request(id, request)
    }

    pub fn send_request(&mut self, id: PlayerId, request: StackRequest) -> bool {
        let number = request.id;
        self.send(id, GamePacket::ItemStackRequest(vec![request]));
        let sent = self.sent.get(&id).into_iter().flatten();
        let mut answers = sent.rev().filter_map(|packet| match packet {
            GamePacket::ItemStackResponse(responses) => responses.last(),
            _ => None,
        });
        answers.next().is_some_and(|answer| {
            answer.request_id == number && answer.outcome != StackOutcome::Rejected
        })
    }

    #[must_use]
    pub fn inventory_slot(&self, id: PlayerId, slot: u8) -> SlotRef {
        let inventory = self.player(id).map(PlaySession::inventory);
        let instances = inventory.map(PlayerInventory::instances);
        let instance = instances.and_then(|slots| slots.into_iter().nth(slot.into()));
        SlotRef {
            container: CONTAINER_COMBINED_HOTBAR_AND_INVENTORY,
            dynamic_id: None,
            slot,
            stack_id: instance.map_or(0, |instance| instance.stack_id),
        }
    }

    #[must_use]
    pub fn cursor_slot(&self, id: PlayerId) -> SlotRef {
        let inventory = self.player(id).map(PlaySession::inventory);
        SlotRef {
            container: CONTAINER_CURSOR,
            dynamic_id: None,
            slot: 0,
            stack_id: inventory.map_or(0, |inventory| inventory.cursor_instance().stack_id),
        }
    }

    #[must_use]
    pub fn grid_slot(&self, id: PlayerId, cell: u8) -> SlotRef {
        let session = self.player(id);
        let grid = session.map(|session| session.inventory().grid());
        let instance = grid.and_then(|grid| grid.into_iter().nth(cell.into()));
        let station = session.and_then(PlaySession::open_station);
        let stack_id = instance.map_or(0, |instance| instance.stack_id);
        let slot = station.and_then(|station| station.grid_slot(cell, stack_id));
        slot.unwrap_or(SlotRef {
            container: CONTAINER_CRAFTING_INPUT,
            dynamic_id: None,
            slot: LARGE_GRID + cell,
            stack_id,
        })
    }

    #[must_use]
    pub fn created_slot() -> SlotRef {
        SlotRef {
            container: CONTAINER_CREATED_OUTPUT,
            dynamic_id: None,
            slot: CREATED_OUTPUT_SLOT,
            stack_id: 0,
        }
    }

    pub fn lay(&mut self, id: PlayerId, cell: u8, item: &str, count: u8) -> bool {
        if !self.hold(id, item, count.into()) {
            return false;
        }
        let held = self
            .player(id)
            .map(|session| session.inventory().held_slot());
        let place = StackAction::Place {
            count,
            source: self.inventory_slot(id, held.unwrap_or_default()),
            destination: self.grid_slot(id, cell),
        };
        self.move_items(id, vec![place])
    }

    fn respond(&mut self, id: PlayerId, answer: FormAnswer) {
        if let Some(form) = self.level_of(id).open_form(id).map(|form| form.id) {
            self.send(
                id,
                GamePacket::FormResponse(FormResponse { id: form, answer }),
            );
        }
    }

    pub fn say(&mut self, id: PlayerId, message: &str) {
        let said = AuthoredText {
            name: String::new(),
            xuid: String::new(),
            message: message.to_owned(),
        };
        self.send(id, GamePacket::Text(Text::Chat(said)));
    }

    pub fn run(&mut self, id: PlayerId, line: &str) -> Vec<String> {
        let request = CommandRequest {
            line: line.to_owned(),
            origin: CommandOrigin {
                kind: "player".to_owned(),
                uuid: [0; 16],
                request_id: String::new(),
                player_id: 0,
            },
            is_internal: false,
        };
        self.send(id, GamePacket::CommandRequest(Box::new(request)));
        let sent = self.sent.entry(id).or_default();
        let answers = sent.extract_if(.., |packet| matches!(packet, GamePacket::CommandOutput(_)));
        let messages = answers.flat_map(|answer| match answer {
            GamePacket::CommandOutput(output) => output.messages,
            _ => Vec::new(),
        });
        messages
            .map(|message| {
                let parts = [message.text].into_iter().chain(message.parameters);
                parts.collect::<Vec<String>>().join("|")
            })
            .collect()
    }

    pub fn messages(&mut self, id: PlayerId) -> Vec<String> {
        let texts = self.packets(id).into_iter().filter_map(|packet| {
            let GamePacket::Text(text) = packet else {
                return None;
            };
            Some(match text {
                Text::Chat(said) => format!("<{}> {}", said.name, said.message),
                Text::Whisper(said) => format!("{} whispers: {}", said.name, said.message),
                Text::System(message)
                | Text::Tip(message)
                | Text::Popup(message)
                | Text::JukeboxPopup(message) => message,
                Text::Translation { key, parameters } => {
                    let parts = [key.to_owned()].into_iter().chain(parameters);
                    parts.collect::<Vec<String>>().join("|")
                }
            })
        });
        texts.map(|text| clean_message(&text)).collect()
    }

    pub fn input(&mut self, id: PlayerId, change: impl FnOnce(&mut PlayerAuthInput)) {
        if self.player(id).is_some_and(PlaySession::is_resyncing) {
            self.send_input(id, |_| {});
        }
        self.send_input(id, change);
    }

    fn send_input(&mut self, id: PlayerId, change: impl FnOnce(&mut PlayerAuthInput)) {
        self.input_tick += 1;
        let session = self.player(id);
        let [x, y, z] = session.map_or(SPAWN, |session| session.position());
        let [pitch, yaw, head_yaw] = session.map_or([0.0; 3], |session| session.rotation());
        let mut input = PlayerAuthInput {
            flags: 0,
            pitch,
            yaw,
            head_yaw,
            position: [x, y + PLAYER_EYE_HEIGHT, z],
            tick: self.input_tick,
            use_item: None,
            stack_request: None,
            block_actions: Vec::new(),
        };
        change(&mut input);
        self.send(id, GamePacket::PlayerAuthInput(Box::new(input)));
    }

    pub fn press(&mut self, id: PlayerId, flag: u32) {
        self.input(id, |input| {
            input.flags = 1_u128.checked_shl(flag).unwrap_or_default();
        });
    }

    pub fn walk_to(&mut self, id: PlayerId, [x, y, z]: [f32; 3]) {
        self.input(id, |input| {
            input.position = [x, y + PLAYER_EYE_HEIGHT, z];
        });
    }

    pub fn attack(&mut self, id: PlayerId, target: PlayerId) {
        let held = self
            .player(id)
            .map(|session| session.inventory().held_slot());
        let attack = InventoryTransaction::Attack {
            target,
            hotbar_slot: held.unwrap_or_default().into(),
        };
        self.send(id, GamePacket::InventoryTransaction(attack));
    }

    pub fn click_player(&mut self, id: PlayerId, target: PlayerId) {
        let held = self
            .player(id)
            .map(|session| session.inventory().held_slot());
        let click = InventoryTransaction::ClickActor {
            target,
            hotbar_slot: held.unwrap_or_default().into(),
        };
        self.send(id, GamePacket::InventoryTransaction(click));
    }

    pub fn fall(&mut self, id: PlayerId, distance: f32) {
        let [x, y, z] = self.player(id).map_or(SPAWN, PlaySession::position);
        let mut height = 0.0;
        while height < distance {
            height = distance.min(height + LONGEST_STEP);
            self.walk_to(id, [x, y + height, z]);
        }
        while height > 0.0 {
            height = (height - LONGEST_STEP).max(0.0);
            self.walk_to(id, [x, y + height, z]);
        }
    }

    pub fn respawn(&mut self, id: PlayerId) {
        let ready = Respawn {
            position: SPAWN,
            state: RESPAWN_CLIENT_READY,
            runtime_id: id,
        };
        self.send(id, GamePacket::Respawn(ready));
        let action = PlayerAction {
            runtime_id: id,
            action: PLAYER_ACTION_RESPAWN,
        };
        self.send(id, GamePacket::PlayerAction(action));
    }

    pub fn break_block(&mut self, id: PlayerId, position: [i32; 3]) {
        self.input(id, |input| {
            input.block_actions.push(BlockAction {
                action: BLOCK_ACTION_START_BREAK,
                position,
                face: FACE_UP.into(),
            });
        });
    }

    pub fn hold(&mut self, id: PlayerId, item: &str, count: u16) -> bool {
        let (Some(name), Some(stack)) = (
            self.level_of(id)
                .profile(id)
                .map(|profile| profile.name.clone()),
            self.level_of(id).item(item, count),
        ) else {
            return false;
        };
        self.console(&format!("give \"{name}\" {item} {count}"));
        let slot = self.player(id).and_then(|session| {
            let inventory = session.inventory();
            (0..HOTBAR_SLOTS).find(|slot| {
                let held = inventory.slot(usize::from(*slot));
                held.is_some_and(|held| held.network_id == stack.network_id)
            })
        });
        let Some(hotbar_slot) = slot else {
            return false;
        };
        self.select(id, hotbar_slot);
        true
    }

    pub fn select(&mut self, id: PlayerId, hotbar_slot: u8) {
        let stack = self
            .player(id)
            .and_then(|session| session.inventory().slot(usize::from(hotbar_slot)));
        let equipment = MobEquipment {
            runtime_id: id,
            item: held_item(stack),
            inventory_slot: hotbar_slot,
            hotbar_slot,
            window: 0,
        };
        self.send(id, GamePacket::MobEquipment(equipment));
    }

    pub fn click_block(&mut self, id: PlayerId, position: [i32; 3]) {
        self.use_item(id, USE_ITEM_CLICK_BLOCK, position, FACE_UP);
    }

    pub fn click_face(&mut self, id: PlayerId, position: [i32; 3], face: u8) {
        self.use_item(id, USE_ITEM_CLICK_BLOCK, position, face);
    }

    pub fn click_air(&mut self, id: PlayerId) {
        self.use_item(id, USE_ITEM_CLICK_AIR, [0; 3], FACE_UP);
    }

    pub fn drop_held(&mut self, id: PlayerId) {
        let Some(session) = self.player(id) else {
            return;
        };
        let item = ItemDrop {
            slot: session.inventory().held_slot().into(),
            held: held_item(session.inventory().held()),
            count: 1,
        };
        let request_id = 0;
        let drop = InventoryTransaction::Drop { request_id, item };
        self.send(id, GamePacket::InventoryTransaction(drop));
    }

    fn use_item(&mut self, id: PlayerId, action: i32, position: [i32; 3], face: u8) {
        let Some(session) = self.player(id) else {
            return;
        };
        let [x, y, z] = session.position();
        let use_item = UseItem {
            action,
            trigger: PLAYER_INPUT,
            position,
            face,
            hotbar_slot: session.inventory().held_slot().into(),
            hand: 0,
            held: held_item(session.inventory().held()),
            player_position: [x, y + PLAYER_EYE_HEIGHT, z],
            clicked_position: [0.5, 1.0, 0.5],
            block_runtime_id: self
                .level_of(id)
                .world()
                .block(position)
                .unwrap_or_default(),
            prediction: PREDICTED_SUCCESS,
        };
        let transaction = InventoryTransaction::UseItem(use_item);
        self.send(id, GamePacket::InventoryTransaction(transaction));
    }
}

fn held_item(held: Option<&ItemStack>) -> HeldItem {
    held.map_or(
        HeldItem {
            network_id: 0,
            count: 0,
            metadata: 0,
            block_runtime_id: 0,
            stack_id: 0,
        },
        |held| HeldItem {
            network_id: held.network_id,
            count: held.count,
            metadata: held.metadata,
            block_runtime_id: held.block_runtime_id,
            stack_id: 0,
        },
    )
}
