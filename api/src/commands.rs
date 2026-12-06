//! Typed commands with literal branches and bounded numeric arguments.

use crate::{
    Command, InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi,
    content::World, entities::Entity, guard, s,
};
use std::{ffi::c_void, mem::offset_of};

#[derive(Clone, Copy)]
pub struct Commands(InterfacePrefix<abi::CommandsV1>);

pub fn require() -> Result<Commands, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:commands v1.
    unsafe { InterfacePrefix::require(abi::COMMANDS, 1, offset_of!(abi::CommandsV1, string)) }
        .map(Commands)
}

pub enum Argument {
    Literal,
    Integer { min: i32, max: i32 },
    Float { min: f32, max: f32 },
    String,
    Word,
    Identifier,
    Greedy,
    Uuid,
    Identifier,
    Entity,
    Entities,
    Player,
    Players,
}

pub struct Node<'a> {
    /// Omit for a child of the root. Otherwise index an earlier node.
    pub parent: Option<u32>,
    pub name: &'a str,
    pub argument: Argument,
    /// Set on nodes that call Mod::command.
    pub tag: Option<u64>,
}

pub struct Branch<'a> {
    pub node: Node<'a>,
    /// Additional operator level required on this branch (0 through 4).
    pub op_level: u8,
}

impl Node<'_> {
    fn encode(&self) -> abi::CommandNode {
        let (kind, min, max) = match self.argument {
            Argument::Literal => (abi::COMMAND_LITERAL, 0, 0),
            Argument::Integer { min, max } => (abi::COMMAND_INTEGER, min, max),
            Argument::Float { min, max } => (
                abi::COMMAND_FLOAT,
                min.to_bits() as i32,
                max.to_bits() as i32,
            ),
            Argument::String => (abi::COMMAND_STRING, 0, 0),
            Argument::Word => (abi::COMMAND_WORD, 0, 0),
            Argument::Identifier => (abi::COMMAND_IDENTIFIER, 0, 0),
            Argument::Greedy => (abi::COMMAND_GREEDY, 0, 0),
            Argument::Uuid => (abi::COMMAND_UUID, 0, 0),
            Argument::Identifier => (abi::COMMAND_IDENTIFIER, 0, 0),
            Argument::Entity => (abi::COMMAND_ENTITY, 0, 0),
            Argument::Entities => (abi::COMMAND_ENTITIES, 0, 0),
            Argument::Player => (abi::COMMAND_PLAYER, 0, 0),
            Argument::Players => (abi::COMMAND_PLAYERS, 0, 0),
        };
        abi::CommandNode {
            name: s(self.name),
            parent: self.parent.unwrap_or(abi::COMMAND_ROOT),
            kind,
            min,
            max,
            executable: self.tag.is_some(),
            tag: self.tag.unwrap_or_default(),
        }
    }
}

impl Branch<'_> {
    fn encode(&self) -> abi::CommandBranch {
        abi::CommandBranch {
            node: self.node.encode(),
            op_level: self.op_level,
        }
    }
}

impl Commands {
    pub fn require_tree(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CommandsV1, uuid))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::COMMANDS,
                version: 1,
            })
    }

    pub fn require_branches(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CommandsV1, float))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::COMMANDS,
                version: 1,
            })
    }

    pub fn require_selectors(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CommandsV1, failure))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::COMMANDS,
                version: 1,
            })
    }

    pub fn add(
        self,
        registry: &mut Registry<'_>,
        name: &str,
        description: &str,
        op_level: u8,
        nodes: &[Node<'_>],
    ) -> Result<(), RegistrationError> {
        if nodes.iter().any(|node| {
            matches!(
                node.argument,
                Argument::Float { .. }
                    | Argument::Word
                    | Argument::Uuid
                    | Argument::Identifier
                    | Argument::Greedy
            )
        }) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let nodes: Vec<_> = nodes.iter().map(Node::encode).collect();
        // SAFETY: registration and all node data are valid for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add).read())(
                registry.reg,
                s(name),
                s(description),
                op_level,
                nodes.as_ptr(),
                nodes.len(),
            )
        })
    }

    pub fn add_branches(
        self,
        registry: &mut Registry<'_>,
        name: &str,
        description: &str,
        op_level: u8,
        branches: &[Branch<'_>],
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::CommandsV1, add_branches))
            .ok_or(RegistrationError::InvalidDefinition)?;
        if branches.iter().any(|branch| {
            matches!(
                branch.node.argument,
                Argument::Word | Argument::Uuid | Argument::Identifier | Argument::Greedy
            )
        }) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let nodes: Vec<_> = branches.iter().map(Branch::encode).collect();
        // SAFETY: checked field; registration and all node data are valid for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_branches).read())(
                registry.reg,
                s(name),
                s(description),
                op_level,
                nodes.as_ptr(),
                nodes.len(),
            )
        })
    }

    /// Register a typed tree whose root directly invokes the optional callback tag.
    pub fn add_tree(
        self,
        registry: &mut Registry<'_>,
        name: &str,
        description: &str,
        op_level: u8,
        root_tag: Option<u64>,
        branches: &[Branch<'_>],
    ) -> Result<(), RegistrationError> {
        self.require_tree()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let nodes: Vec<_> = branches.iter().map(Branch::encode).collect();
        // SAFETY: the full extension was checked and definitions are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add_tree).read())(
                registry.reg,
                s(name),
                s(description),
                op_level,
                root_tag.is_some(),
                root_tag.unwrap_or_default(),
                nodes.as_ptr(),
                nodes.len(),
            )
        })
    }

    /// Return the bytes of a parsed UUID in network byte order.
    pub fn uuid(self, command: &Command<'_>, name: &str) -> Option<[u8; 16]> {
        let api = self.0.upto(offset_of!(abi::CommandsV1, uuid))?;
        let mut out = [0; 16];
        // SAFETY: checked field, live source, borrowed name and output slot.
        unsafe { ((&raw const (*api).uuid).read())(command.source, s(name), &raw mut out) }
            .then_some(out)
    }

    pub fn float(self, command: &Command<'_>, name: &str) -> Option<f32> {
        let api = self.0.upto(offset_of!(abi::CommandsV1, float))?;
        let mut out = 0.;
        // SAFETY: checked field, live command source, borrowed name and output slot.
        unsafe { ((&raw const (*api).float).read())(command.source, s(name), &raw mut out) }
            .then_some(out)
    }

    pub fn integer(self, command: &Command<'_>, name: &str) -> Option<i32> {
        let mut out = 0;
        // SAFETY: live command source, borrowed name and space for one integer.
        unsafe {
            ((&raw const (*self.0.ptr).integer).read())(command.source, s(name), &raw mut out)
        }
        .then_some(out)
    }

    pub fn feedback(self, command: &Command<'_>, message: &str) {
        // SAFETY: live command source and borrowed text.
        unsafe { ((&raw const (*self.0.ptr).feedback).read())(command.source, s(message)) }
    }

    pub fn string(self, command: &Command<'_>, name: &str) -> Option<String> {
        let api = self.0.upto(offset_of!(abi::CommandsV1, string))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: checked field, live source and sink.
        unsafe { ((&raw const (*api).string).read())(command.source, s(name), sink) }
            .then(|| String::from_utf8(data).ok())
            .flatten()
    }

    /// Visit the resolved selector in its own world; handles and name are callback-scoped.
    pub fn select<F: FnMut(World<'_>, Entity<'_>, &str)>(
        self,
        command: &Command<'_>,
        name: &str,
        argument: Argument,
        mut f: F,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::CommandsV1, select)) else {
            return false;
        };
        let kind = match argument {
            Argument::Entity => abi::COMMAND_ENTITY,
            Argument::Entities => abi::COMMAND_ENTITIES,
            Argument::Player => abi::COMMAND_PLAYER,
            Argument::Players => abi::COMMAND_PLAYERS,
            _ => return false,
        };
        // SAFETY: checked field; the callback and context are synchronous.
        unsafe {
            ((&raw const (*api).select).read())(
                command.source,
                s(name),
                kind,
                (&raw mut f).cast(),
                visit::<F>,
            )
        }
    }

    pub fn online_player<F: FnMut(World<'_>, Entity<'_>, &str)>(
        self,
        command: &Command<'_>,
        name: &str,
        mut f: F,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::CommandsV1, online_player)) else {
            return false;
        };
        // SAFETY: checked field; the callback and context are synchronous.
        unsafe {
            ((&raw const (*api).online_player).read())(
                command.source,
                s(name),
                (&raw mut f).cast(),
                visit::<F>,
            )
        }
    }

    /// Resolve a previously seen name, including a player currently offline.
    pub fn cached_player_uuid(self, command: &Command<'_>, name: &str) -> Option<[u8; 16]> {
        let api = self
            .0
            .upto(offset_of!(abi::CommandsV1, cached_player_uuid))?;
        let mut uuid = [0; 16];
        // SAFETY: checked field, borrowed name and live command context and output.
        unsafe {
            ((&raw const (*api).cached_player_uuid).read())(command.source, s(name), &raw mut uuid)
        }
        .then_some(uuid)
    }

    /// Get the resolved position and yaw/pitch of the command source.
    pub fn origin(self, command: &Command<'_>) -> Option<([f64; 3], [f32; 2])> {
        let api = self.0.upto(offset_of!(abi::CommandsV1, origin))?;
        let mut pos = abi::Vec3([0.; 3]);
        let mut angles = [0.; 2];
        // SAFETY: checked field and live command context and output slots.
        unsafe {
            ((&raw const (*api).origin).read())(command.source, &raw mut pos, &raw mut angles)
        }
        .then_some((pos.0, angles))
    }

    /// Return the server's cached name for an online or offline UUID.
    pub fn cached_player_name(self, command: &Command<'_>, uuid: [u8; 16]) -> Option<String> {
        let api = self
            .0
            .upto(offset_of!(abi::CommandsV1, cached_player_name))?;
        let mut name = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut name).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the command context, UUID and synchronous sink are live.
        let found =
            unsafe { ((&raw const (*api).cached_player_name).read())(command.source, &uuid, sink) };
        found.then(|| String::from_utf8(name).ok()).flatten()
    }

    pub fn failure(self, command: &Command<'_>, message: &str) {
        if let Some(api) = self.0.upto(offset_of!(abi::CommandsV1, failure)) {
            // SAFETY: checked field and live source.
            unsafe { ((&raw const (*api).failure).read())(command.source, s(message)) }
        }
    }
}

unsafe extern "C" fn visit<F: FnMut(World<'_>, Entity<'_>, &str)>(
    ctx: *mut c_void,
    world: abi::WorldRef,
    entity: abi::EntityRef,
    name: abi::Str,
) {
    guard("command entity visitor", (), || {
        if let (Some(world), Some(entity)) = (World::borrowed(world), Entity::borrowed(entity)) {
            // SAFETY: context and name are live during the synchronous call.
            unsafe { (&mut *ctx.cast::<F>())(world, entity, name.str()) };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_extension_requires_complete_prefix() {
        let legacy = Commands(InterfacePrefix {
            ptr: std::ptr::null(),
            size: offset_of!(abi::CommandsV1, add_tree),
        });
        assert!(legacy.require_branches().is_ok());
        assert!(legacy.require_tree().is_err());
        let truncated = Commands(InterfacePrefix {
            ptr: std::ptr::null(),
            size: offset_of!(abi::CommandsV1, uuid) + size_of::<usize>() - 1,
        });
        assert!(truncated.require_tree().is_err());
        let complete = Commands(InterfacePrefix {
            ptr: std::ptr::null(),
            size: size_of::<abi::CommandsV1>(),
        });
        assert!(complete.require_tree().is_ok());
    }

    #[test]
    fn branch_extension_requires_complete_prefix() {
        for size in [
            offset_of!(abi::CommandsV1, add_branches),
            offset_of!(abi::CommandsV1, float),
        ] {
            let commands = Commands(InterfacePrefix {
                ptr: std::ptr::null(),
                size,
            });
            assert!(commands.require_selectors().is_ok());
            assert!(commands.require_branches().is_err());
        }
        let commands = Commands(InterfacePrefix {
            ptr: std::ptr::null(),
            size: size_of::<abi::CommandsV1>(),
        });
        assert!(commands.require_branches().is_ok());
    }

    #[test]
    fn float_argument_preserves_fractional_signed_bounds() {
        let raw = Node {
            parent: Some(2),
            name: "value",
            argument: Argument::Float {
                min: -0.25,
                max: 0.75,
            },
            tag: Some(7),
        }
        .encode();
        assert_eq!(raw.kind, abi::COMMAND_FLOAT);
        assert_eq!(raw.parent, 2);
        assert_eq!(f32::from_bits(raw.min as u32), -0.25);
        assert_eq!(f32::from_bits(raw.max as u32), 0.75);
        assert!(raw.executable);
        assert_eq!(raw.tag, 7);
    }
}
