package dev.moddedmc.fixture.sethome;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
import net.minecraft.network.chat.Component;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;

import com.mojang.brigadier.context.CommandContext;
import com.mojang.brigadier.exceptions.CommandSyntaxException;

/** /sethome and /home with a cooldown, homes saved to a text file. No mixins. */
public class SetHome implements ModInitializer {
	static final int COOLDOWN_TICKS = 200;

	record Home(String dimension, double x, double y, double z, float yaw, float pitch) {}

	final Map<String, Home> homes = new HashMap<>();
	final Map<String, Integer> lastUse = new HashMap<>();
	Path file;
	boolean readOnly;

	@Override
	public void onInitialize() {
		file = FabricLoader.getInstance().getConfigDir().resolve("sethome-homes.txt");
		load();
		CommandRegistrationCallback.EVENT.register((dispatcher, registryAccess, environment) -> {
			dispatcher.register(Commands.literal("sethome").executes(this::setHome));
			dispatcher.register(Commands.literal("home").executes(this::home));
		});
	}

	int setHome(CommandContext<CommandSourceStack> ctx) throws CommandSyntaxException {
		ServerPlayer player = ctx.getSource().getPlayerOrException();
		String dimension = player.level().dimension().identifier().toString();
		homes.put(player.getGameProfile().name(), new Home(dimension,
				player.getX(), player.getY(), player.getZ(), player.getYRot(), player.getXRot()));
		if (!save()) {
			player.sendSystemMessage(Component.literal("Could not save your home."));
			return 0;
		}
		player.sendSystemMessage(Component.literal("Home set."));
		return 1;
	}

	int home(CommandContext<CommandSourceStack> ctx) throws CommandSyntaxException {
		ServerPlayer player = ctx.getSource().getPlayerOrException();
		String name = player.getGameProfile().name();
		Home home = homes.get(name);
		if (home == null) {
			player.sendSystemMessage(Component.literal("No home set."));
			return 0;
		}
		int now = ctx.getSource().getServer().getTickCount();
		Integer last = lastUse.get(name);
		if (last != null && now - last < COOLDOWN_TICKS) {
			int seconds = (COOLDOWN_TICKS - (now - last) + 19) / 20;
			player.sendSystemMessage(Component.literal("Home is on cooldown for " + seconds + "s."));
			return 0;
		}
		ServerLevel level = null;
		for (ServerLevel candidate : ctx.getSource().getServer().getAllLevels()) {
			if (candidate.dimension().identifier().toString().equals(home.dimension())) {
				level = candidate;
			}
		}
		if (level == null) {
			player.sendSystemMessage(Component.literal("Your home's dimension is gone."));
			return 0;
		}
		lastUse.put(name, now);
		player.teleportTo(level, home.x(), home.y(), home.z(), Set.of(), home.yaw(), home.pitch(), true);
		player.sendSystemMessage(Component.literal("Teleported home."));
		return 1;
	}

	void load() {
		if (!Files.exists(file)) {
			return;
		}
		List<String> lines;
		try {
			lines = Files.readAllLines(file, StandardCharsets.UTF_8);
		} catch (IOException e) {
			// Saving now would replace homes we never read.
			readOnly = true;
			System.err.println("sethome: could not read " + file + "; homes will not be saved: " + e);
			return;
		}
		for (String line : lines) {
			String[] p = line.split(" ");
			try {
				if (p.length == 7) {
					homes.put(p[0], new Home(p[1], Double.parseDouble(p[2]), Double.parseDouble(p[3]),
							Double.parseDouble(p[4]), Float.parseFloat(p[5]), Float.parseFloat(p[6])));
				}
			} catch (NumberFormatException e) {
				System.err.println("sethome: skipping malformed home in " + file + ": " + line);
			}
		}
	}

	boolean save() {
		if (readOnly) {
			return false;
		}
		StringBuilder out = new StringBuilder();
		for (Map.Entry<String, Home> e : homes.entrySet()) {
			Home h = e.getValue();
			out.append(e.getKey()).append(' ').append(h.dimension()).append(' ').append(h.x()).append(' ')
					.append(h.y()).append(' ').append(h.z()).append(' ').append(h.yaw()).append(' ')
					.append(h.pitch()).append('\n');
		}
		// Write beside the file, then swap it in, so a failed write leaves the old homes intact.
		Path partial = file.resolveSibling(file.getFileName() + ".partial");
		try {
			Files.createDirectories(file.getParent());
			Files.writeString(partial, out.toString(), StandardCharsets.UTF_8);
			Files.move(partial, file, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
			return true;
		} catch (IOException e) {
			System.err.println("sethome: could not save " + file + ": " + e);
			return false;
		}
	}
}
