import { useEffect, useState } from "react";
import { Globe, House, Network, Router } from "lucide-react";
import { api, type ServerConfig } from "~/api";
import { Button } from "~/components/ui/button";
import {
  Dialog,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogPanel,
  DialogPopup,
  DialogTitle,
} from "~/components/ui/dialog";
import { Input } from "~/components/ui/input";
import { Select, SelectItem, SelectPopup, SelectTrigger, SelectValue } from "~/components/ui/select";
import { Switch } from "~/components/ui/switch";
import { errorText } from "~/lib/hooks";
import { toast } from "~/lib/toast";
import { cn } from "~/lib/utils";

const NAME = /^[A-Za-z0-9][A-Za-z0-9_-]{0,31}$/;

type Hosting = "lan" | "playit" | "tailscale" | "forward";

export const HOSTING: {
  id: Hosting;
  title: string;
  blurb: string;
  icon: typeof House;
  steps: (port: number) => string[];
}[] = [
  {
    id: "lan",
    title: "Same Wi-Fi",
    blurb: "Friends in your house. Nothing to set up.",
    icon: House,
    steps: (port) => [
      "Friends on your network open Multiplayer → Add Server.",
      `They use this PC's local address with port ${port} (shown on the server page, or run ipconfig and use the IPv4 address).`,
    ],
  },
  {
    id: "playit",
    title: "playit.gg",
    blurb: "One game tunnel. Matching host and Companion versions can send mod assets over it.",
    icon: Globe,
    steps: () => [
      "Make the server, then click Get a playit address at the top of its page.",
      "Sign in to playit.gg in the browser window that opens and approve moddedMC. A free account is enough.",
      "moddedMC sets up a game tunnel and runs playit whenever the server runs.",
      "For mods, your friends need the Companion that matches the server. Older versions, or packs too large for in-game delivery, still need a reachable pack URL.",
      "Copy the playit.gg address next to the server's name and share it with your friends.",
    ],
  },
  {
    id: "tailscale",
    title: "Tailscale",
    blurb: "Private: only people you invite can reach it.",
    icon: Network,
    steps: (port) => [
      "Install Tailscale from tailscale.com/download and sign in.",
      "Share this machine with your friends from the Tailscale admin console, and have them install Tailscale too.",
      `They join with this PC's Tailscale name or 100.x address and port ${port}.`,
    ],
  },
  {
    id: "forward",
    title: "Port forwarding",
    blurb: "For people comfortable with their router.",
    icon: Router,
    steps: (port) => [
      "Give this PC a fixed local address in your router (DHCP reservation).",
      `Forward TCP port ${port} to that address.`,
      "Allow the server through Windows Firewall when it asks.",
      'Share your public IP (search "what is my ip") with the port.',
    ],
  },
];

export function NewServerDialog({
  open,
  onOpenChange,
  onCreated,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (device: string, server: string) => void;
}) {
  const [step, setStep] = useState<1 | 2>(1);
  const [name, setName] = useState("");
  const [port, setPort] = useState(25565);
  const [seed, setSeed] = useState("");
  const [gamemode, setGamemode] = useState<ServerConfig["gamemode"]>("Survival");
  const [difficulty, setDifficulty] = useState<ServerConfig["difficulty"]>("Normal");
  const [hardcore, setHardcore] = useState(false);
  const [worldType, setWorldType] = useState("default");
  const [worldTypes, setWorldTypes] = useState<string[]>(["default"]);
  const [hosting, setHosting] = useState<Hosting>("playit");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (open) {
      setStep(1);
      setName("");
      setPort(25565);
      setSeed("");
      setGamemode("Survival");
      setDifficulty("Normal");
      setHardcore(false);
      setWorldType("default");
      setBusy(false);
      // An older agent has no world types; then only the default is offered.
      api.worldTypes("local").then(setWorldTypes, () => setWorldTypes(["default"]));
    }
  }, [open]);

  const valid = NAME.test(name) && Number.isInteger(port) && port >= 1 && port <= 65535;

  const create = async () => {
    setBusy(true);
    try {
      const exe = await api.runtimeServerExe();
      // New servers go on this PC, running the server files the app installed.
      await api.createServer("local", {
        name,
        exe,
        port,
        seed: seed.trim() || undefined,
        gamemode,
        difficulty,
        hardcore,
        world_type: worldType === "default" ? undefined : worldType,
      });
      onCreated("local", name);
      setStep(2);
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const guide = HOSTING.find((h) => h.id === hosting)!;

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogPopup className="sm:max-w-xl">
        {step === 1 ? (
          <>
            <DialogHeader>
              <DialogTitle>New server</DialogTitle>
              <DialogDescription>
                A fresh world. You can change everything but the seed later in its Settings.
              </DialogDescription>
            </DialogHeader>
            <DialogPanel className="flex flex-col gap-4">
              <Field label="Name" hint="Letters, numbers, - and _. Used for its folder.">
                <Input
                  autoFocus
                  value={name}
                  placeholder="survival"
                  onChange={(e) => setName(e.target.value)}
                />
              </Field>
              <Field
                label="Port"
                hint="25565 is Minecraft's default. Each server on a PC needs its own, and a modded server also uses the next port up."
              >
                <Input
                  type="number"
                  min={1}
                  max={65535}
                  step={1}
                  className="w-32 tabular-nums"
                  value={port}
                  onChange={(e) => setPort(Number(e.target.value) || 0)}
                />
              </Field>
              <Field
                label="Seed"
                hint="Optional. Leave blank for a random world. Can't be changed after the server is made."
              >
                <Input
                  value={seed}
                  placeholder="Random"
                  spellCheck={false}
                  onChange={(e) => setSeed(e.target.value)}
                />
              </Field>
              <div className="grid grid-cols-2 gap-4">
                <Pick label="Game mode" value={gamemode} options={GAMEMODES} onChange={setGamemode} />
                <Pick label="Difficulty" value={difficulty} options={DIFFICULTIES} onChange={setDifficulty} />
                {worldTypes.length > 1 && (
                  <Pick
                    label="World type"
                    value={worldType}
                    options={worldTypes}
                    format={worldTypeLabel}
                    onChange={setWorldType}
                  />
                )}
                <label className="flex items-center gap-2 self-end pb-2 text-sm">
                  <Switch checked={hardcore} onCheckedChange={setHardcore} /> Hardcore
                </label>
              </div>
            </DialogPanel>
            <DialogFooter>
              <Button variant="ghost" onClick={() => onOpenChange(false)}>
                Cancel
              </Button>
              <Button disabled={!valid || busy} onClick={create}>
                Create
              </Button>
            </DialogFooter>
          </>
        ) : (
          <>
            <DialogHeader>
              <DialogTitle>How will friends join?</DialogTitle>
              <DialogDescription>
                {name} is ready. Pick how players reach it; you can come back to this any time.
              </DialogDescription>
            </DialogHeader>
            <DialogPanel className="flex flex-col gap-4">
              <div className="grid grid-cols-2 gap-2">
                {HOSTING.map((h) => (
                  <button
                    key={h.id}
                    onClick={() => setHosting(h.id)}
                    className={cn(
                      "flex flex-col gap-1 rounded-xl border p-3 text-left transition-colors",
                      hosting === h.id ? "border-primary bg-primary/8" : "hover:bg-accent",
                    )}
                  >
                    <span className="flex items-center gap-2 font-medium text-sm">
                      <h.icon className="size-4" /> {h.title}
                    </span>
                    <span className="text-muted-foreground text-xs">{h.blurb}</span>
                  </button>
                ))}
              </div>
              <ol className="flex flex-col gap-2 rounded-xl border bg-card p-4 text-sm">
                {guide.steps(port).map((s, i) => (
                  <li key={i} className="flex gap-3">
                    <span className="flex size-5 shrink-0 items-center justify-center rounded-full bg-muted font-medium text-xs">
                      {i + 1}
                    </span>
                    <span className="select-text">{s}</span>
                  </li>
                ))}
              </ol>
            </DialogPanel>
            <DialogFooter>
              <Button onClick={() => onOpenChange(false)}>Done</Button>
            </DialogFooter>
          </>
        )}
      </DialogPopup>
    </Dialog>
  );
}

const GAMEMODES: ServerConfig["gamemode"][] = ["Survival", "Creative", "Adventure", "Spectator"];
const DIFFICULTIES: ServerConfig["difficulty"][] = ["Peaceful", "Easy", "Normal", "Hard"];

/** "large_biomes" -> "Large biomes". */
function worldTypeLabel(id: string) {
  const words = id.replace(/[_-]/g, " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function Pick<T extends string>({
  label,
  value,
  options,
  format = (o) => o,
  onChange,
}: {
  label: string;
  value: T;
  options: T[];
  format?: (option: T) => string;
  onChange: (value: T) => void;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <span className="font-medium text-sm">{label}</span>
      <Select value={value} onValueChange={(v) => v && onChange(v as T)}>
        <SelectTrigger aria-label={label}>
          <SelectValue>{format(value)}</SelectValue>
        </SelectTrigger>
        <SelectPopup>
          {options.map((o) => (
            <SelectItem key={o} value={o}>
              {format(o)}
            </SelectItem>
          ))}
        </SelectPopup>
      </Select>
    </div>
  );
}

function Field({ label, hint, children }: { label: string; hint?: string; children: React.ReactNode }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="font-medium text-sm">{label}</span>
      {children}
      {hint && <span className="text-muted-foreground text-xs">{hint}</span>}
    </label>
  );
}
