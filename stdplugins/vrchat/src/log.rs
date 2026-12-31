//! What VRChat's log says about who is there.

#[derive(Debug, PartialEq)]
pub struct Change {
    pub joined: bool,
    pub name: String,
}

/// Where the user is, as far as the log was read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum World {
    /// Reading began in the middle of the log: taken as in a world.
    Unknown,
    /// On the way: who was there already is listed as joining, up to the user's own line; and
    /// everyone in the world that was left as leaving.
    Between,
    In,
}

impl World {
    /// `2026.12.26 00:24:44 Debug      -  [Behaviour] OnPlayerJoined Name (usr_…)`
    pub fn line(&mut self, line: &[u8]) -> Option<Change> {
        const MARK: &[u8] = b" -  [Behaviour] ";
        // After the time and the level. Texts from worlds have no such mark there.
        let at = line.get(..48.min(line.len()))?.windows(MARK.len()).position(|w| w == MARK)?;
        let text = String::from_utf8_lossy(&line[at + MARK.len()..]);
        let text = text.trim_end();
        if text == "OnLeftRoom" || text.starts_with("Entering Room: ") {
            *self = World::Between;
        } else if text.starts_with("Initialized PlayerAPI ") && text.ends_with(" is local") {
            *self = World::In;
        } else if *self != World::Between {
            let (joined, who) = match text.strip_prefix("OnPlayerJoined ") {
                Some(who) => (true, who),
                None => (false, text.strip_prefix("OnPlayerLeft ")?),
            };
            // A name may have brackets of its own.
            let name = who.rsplit_once(" (usr_").map_or(who, |(name, _)| name);
            return Some(Change { joined, name: name.to_string() });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(mut world: World, lines: &[&str]) -> Vec<(bool, String)> {
        let line = |l: &&str| world.line(format!("2026.12.26 00:24:44 Debug      -  {l}\r").as_bytes());
        lines.iter().filter_map(line).map(|c| (c.joined, c.name)).collect()
    }

    #[test]
    fn only_who_comes_and_goes_while_the_user_is_there() {
        let lines = [
            "[Behaviour] Entering Room: A world",
            "[Behaviour] OnPlayerJoined There already (usr_1)",
            "[Behaviour] OnPlayerJoined Me (usr_2)",
            "[Behaviour] Initialized PlayerAPI \"There already\" is remote",
            "[Behaviour] Initialized PlayerAPI \"Me\" is local",
            "[Behaviour] OnPlayerJoined 名前 (x) (usr_3)",
            "[Behaviour] OnPlayerJoinComplete 名前 (x)",
            "[Behaviour] OnPlayerLeftRoom",
            "[Behaviour] OnPlayerLeft There already (usr_1)",
            "[Behaviour] OnLeftRoom",
            "[Behaviour] OnPlayerLeft Me (usr_2)",
            "[Behaviour] OnPlayerLeft 名前 (x) (usr_3)",
        ];
        assert_eq!(told(World::Unknown, &lines), [(true, "名前 (x)".into()), (false, "There already".into())]);
    }

    #[test]
    fn begun_in_the_middle() {
        assert_eq!(told(World::Unknown, &["[Behaviour] OnPlayerLeft A (usr_1)"]), [(false, "A".into())]);
        // Said by a world, not by VRChat.
        assert_eq!(told(World::In, &["Some world says: hello there -  [Behaviour] OnPlayerJoined B (usr_1)", "", "[Behaviour]"]), []);
    }
}
