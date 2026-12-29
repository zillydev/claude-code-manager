//! The UUIDs that name OpenCode's messages and parts to the views, made from its own ids by the reader and the live
//! driver alike.

use uuid::Uuid;

/// Bookmarks store the ids made in it, so it never changes.
const NS: Uuid = Uuid::from_u128(0x6f70_656e_636f_6465_5f6e_735f_6363_6d31);

/// The id of the message OpenCode calls `message` (`msg_…`).
pub fn message_uuid(message: &str) -> Uuid {
    Uuid::new_v5(&NS, message.as_bytes())
}

/// The id of `message`'s part at `index`, its order of arrival, which is its stored `ordinal`.
pub fn part_uuid(message: &str, index: usize) -> Uuid {
    Uuid::new_v5(&NS, format!("{message}:{index}").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_and_each_of_its_parts_have_ids_of_their_own_that_never_change() {
        let message = "msg_f2c1b3d4e5f6AbCdEfGhIjKlMn";
        assert_eq!(message_uuid(message).to_string(), "1c789c64-78da-5284-8357-7e7beb50a808");
        assert_eq!(part_uuid(message, 0).to_string(), "ff3d5bba-8992-5cdf-8ff8-21643108f9ed");
        assert_ne!(part_uuid(message, 0), part_uuid(message, 1));
        assert_ne!(message_uuid(message), message_uuid(&message.to_ascii_lowercase()), "OpenCode's ids differ by case");
    }
}
