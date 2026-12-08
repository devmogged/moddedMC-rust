import { useEffect, useState } from "react";
import { Check, Copy, Download, FileArchive, Globe, Pause, Play, Sprout, Upload, X } from "lucide-react";
import { api, type Device, type ServerInfo } from "~/api";
import { Button } from "~/components/ui/button";
import {
  Dialog,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogPopup,
  DialogTitle,
} from "~/components/ui/dialog";
import { Input } from "~/components/ui/input";
import { Switch } from "~/components/ui/switch";
import { errorText, formatDuration, usePoll } from "~/lib/hooks";
import { toast } from "~/lib/toast";

/** The world's seed, moving the world in and out as a zip, and pregenerating it. */
export function WorldPanel({ device, server }: { device: Device; server: ServerInfo }) {
  return (
    <div className="flex flex-col gap-4 p-6">
      <Seed device={device} server={server} />
      <WorldFile device={device} server={server} />
      <Pregenerate device={device} server={server} />
    </div>
  );
}

function Seed({ device, server }: { device: Device; server: ServerInfo }) {
  const [seed, setSeed] = useState<string | null | undefined>(undefined);
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    api.config(device.id, server.name).then(
      (c) => setSeed(c.seed ?? null),
      () => setSeed(null),
    );
  }, [device.id, server.name]);
  if (seed === undefined) return null;
  return (
    <div className="flex items-center gap-3 rounded-xl border bg-card p-4">
      <Sprout className="size-4 shrink-0" />
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="font-medium text-sm">Seed</span>
        <span className="text-muted-foreground text-xs">
          {seed === null
            ? "Shown here after the server's first start."
            : "Set when the server was made. Make a new server for a different seed."}
        </span>
      </div>
      {seed !== null && (
        <button
          onClick={async () => {
            await navigator.clipboard.writeText(seed);
            setCopied(true);
            window.setTimeout(() => setCopied(false), 1500);
          }}
          className="flex min-w-0 items-center gap-1.5 rounded-md border px-2 py-1 text-sm hover:bg-accent"
          title="Copy the seed"
        >
          <span className="truncate font-mono">{seed}</span>
          {copied ? (
            <Check className="size-3.5 shrink-0 text-success-foreground" />
          ) : (
            <Copy className="size-3.5 shrink-0 text-muted-foreground" />
          )}
        </button>
      )}
    </div>
  );
}

function WorldFile({ device, server }: { device: Device; server: ServerInfo }) {
  const stopped = server.state === "stopped" || server.state === "crashed";
  const [busy, setBusy] = useState<"export" | "import" | null>(null);
  const [confirming, setConfirming] = useState(false);

  const run = async (kind: "export" | "import") => {
    setBusy(kind);
    try {
      const done =
        kind === "export"
          ? await api.saveZip(device.id, server.name, "world.zip")
          : await api.importWorld(device.id, server.name);
      if (done)
        toast(
          kind === "export"
            ? "World saved."
            : "World replaced. The old one is in Backups if you need it back.",
        );
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(null);
      setConfirming(false);
    }
  };

  return (
    <div className="rounded-xl border bg-card p-4">
      <div className="flex items-center gap-2 font-medium text-sm">
        <FileArchive className="size-4" /> World file
      </div>
      <p className="mt-1 text-muted-foreground text-xs">
        {stopped
          ? "Save the world as a .zip to keep or share, or bring in one, like a singleplayer save."
          : "Stop the server to save or replace its world."}
      </p>
      <div className="mt-4 flex gap-2">
        <Button size="sm" variant="outline" disabled={!stopped || !!busy} onClick={() => run("export")}>
          <Download /> {busy === "export" ? "Saving..." : "Save as .zip"}
        </Button>
        <Button size="sm" variant="outline" disabled={!stopped || !!busy} onClick={() => setConfirming(true)}>
          <Upload /> Replace from .zip
        </Button>
      </div>
      <Dialog open={confirming} onOpenChange={(open) => !busy && setConfirming(open)}>
        <DialogPopup showCloseButton={false}>
          <DialogHeader>
            <DialogTitle>Replace {server.name}'s world?</DialogTitle>
            <DialogDescription>
              Pick a world .zip. The current world is backed up first, so you can restore it from Backups.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="ghost" disabled={!!busy} onClick={() => setConfirming(false)}>
              Cancel
            </Button>
            <Button disabled={!!busy} onClick={() => run("import")}>
              {busy === "import" ? "Replacing..." : "Choose .zip"}
            </Button>
          </DialogFooter>
        </DialogPopup>
      </Dialog>
    </div>
  );
}

/** Pregenerating chunks ahead of time (the Chunky port), so exploring doesn't lag. */
function Pregenerate({ device, server }: { device: Device; server: ServerInfo }) {
  const running = server.state === "running";
  const pregen = usePoll(running ? () => api.pregen(device.id, server.name) : null, 1500, [
    device.id,
    server.name,
    running,
  ]);
  const [radius, setRadius] = useState(1000);
  const [circle, setCircle] = useState(true);
  const p = pregen.value;
  const active = p && (p.state === "running" || p.state === "paused");

  const go = async (work: () => Promise<unknown>) => {
    try {
      await work();
      pregen.refresh();
    } catch (err) {
      toast(errorText(err), "error");
    }
  };

  if (!running)
    return (
      <div className="rounded-xl border bg-card p-4">
        <div className="flex items-center gap-2 font-medium text-sm">
          <Globe className="size-4" /> Pregenerate the world
        </div>
        <p className="mt-1 text-muted-foreground text-xs">Start the server to pregenerate its world.</p>
      </div>
    );

  return (
    <>
      <div className="rounded-xl border bg-card p-4">
        <div className="flex items-center gap-2 font-medium text-sm">
          <Globe className="size-4" /> Pregenerate the world
        </div>
        <p className="mt-1 text-muted-foreground text-xs">
          Builds terrain ahead of time so players exploring don't cause lag. Uses every CPU core.
        </p>
        {active && p ? (
          <div className="mt-4 flex flex-col gap-3">
            <div className="h-2 overflow-hidden rounded-full bg-muted">
              <div className="h-full bg-primary transition-[width]" style={{ width: `${p.percent ?? 0}%` }} />
            </div>
            <div className="flex items-center justify-between text-sm">
              <span className="tabular-nums">
                {(p.percent ?? 0).toFixed(1)}% · {p.chunks?.toLocaleString() ?? 0} chunks
                {p.rate ? ` · ${Math.round(p.rate)}/s` : ""} · {formatDuration(p.eta_secs)} left
              </span>
              <div className="flex gap-2">
                {p.state === "running" ? (
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => go(() => api.pregenAction(device.id, server.name, "pause"))}
                  >
                    <Pause /> Pause
                  </Button>
                ) : (
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => go(() => api.pregenAction(device.id, server.name, "continue"))}
                  >
                    <Play /> Continue
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="ghost-destructive"
                  onClick={() => go(() => api.pregenAction(device.id, server.name, "cancel"))}
                >
                  <X /> Cancel
                </Button>
              </div>
            </div>
          </div>
        ) : (
          <div className="mt-4 flex flex-wrap items-center gap-4 text-sm">
            <label className="flex items-center gap-2">
              Radius
              <Input
                type="number"
                className="w-24 tabular-nums"
                value={radius}
                min={16}
                max={30000}
                onChange={(e) => setRadius(Math.max(16, Math.min(30000, Number(e.target.value) || 16)))}
              />
              blocks
            </label>
            <label className="flex items-center gap-2">
              <Switch checked={circle} onCheckedChange={setCircle} /> Circle
            </label>
            <Button
              className="ml-auto"
              onClick={() =>
                go(() =>
                  api.startPregen(device.id, server.name, { radius, center_x: 0, center_z: 0, circle }),
                )
              }
            >
              <Play /> Start
            </Button>
          </div>
        )}
        {p?.state === "finished" && (
          <p className="mt-3 text-success-foreground text-sm">Last run finished.</p>
        )}
      </div>
      {pregen.error && <p className="text-destructive-foreground text-sm">{pregen.error}</p>}
    </>
  );
}
