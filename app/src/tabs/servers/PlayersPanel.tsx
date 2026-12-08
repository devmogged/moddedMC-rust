import { useState, type ReactNode } from "react";
import { Ban, Crown, LogOut, Plus, Undo2, X } from "lucide-react";
import { api, type Device, type Player, type PlayerAction, type ServerInfo } from "~/api";
import { Badge } from "~/components/ui/badge";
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
import { Spinner } from "~/components/ui/spinner";
import { errorText, usePoll } from "~/lib/hooks";
import { toast } from "~/lib/toast";

const NAME = /^[A-Za-z0-9_]{1,16}$/;

const DONE: Record<PlayerAction, string> = {
  kick: "Kicked",
  ban: "Banned",
  pardon: "Unbanned",
  op: "Made an operator:",
  deop: "No longer an operator:",
  "whitelist-add": "Added to the whitelist:",
  "whitelist-remove": "Removed from the whitelist:",
};

/** Who's online, and who is an operator, whitelisted or banned. */
export function PlayersPanel({ device, server }: { device: Device; server: ServerInfo }) {
  const players = usePoll(() => api.players(device.id, server.name), 5000, [device.id, server.name]);
  const [busy, setBusy] = useState<string | null>(null);
  const [asking, setAsking] = useState<{ action: "kick" | "ban"; player: string } | null>(null);
  const running = server.state === "running";
  const p = players.value;
  const ops = new Set(p?.ops.map((o) => o.name.toLowerCase()));

  const act = async (action: PlayerAction, player: string, reason?: string) => {
    setBusy(`${action}/${player}`);
    try {
      await api.playerAction(device.id, server.name, action, player, reason || undefined);
      toast(`${DONE[action]} ${player}.`);
      players.refresh();
      return true;
    } catch (err) {
      toast(errorText(err), "error");
      return false;
    } finally {
      setBusy(null);
    }
  };
  const isBusy = (action: PlayerAction, player: string) => busy === `${action}/${player}`;

  if (players.error && !p) return <p className="p-6 text-destructive-foreground text-sm">{players.error}</p>;
  if (!p)
    return (
      <div className="flex justify-center p-10">
        <Spinner />
      </div>
    );

  return (
    <div className="flex flex-col gap-6 p-6">
      <Group title={running ? `Online · ${p.online.length}` : "Online"}>
        {!running ? (
          <Empty>Start the server to see who's playing.</Empty>
        ) : p.online.length === 0 ? (
          <Empty>Nobody is online right now.</Empty>
        ) : (
          p.online.map((player) => (
            <PlayerRow key={player.name} player={player} op={ops.has(player.name.toLowerCase())}>
              {ops.has(player.name.toLowerCase()) ? (
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={isBusy("deop", player.name)}
                  onClick={() => act("deop", player.name)}
                >
                  <Crown /> Remove operator
                </Button>
              ) : (
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={isBusy("op", player.name)}
                  onClick={() => act("op", player.name)}
                >
                  <Crown /> Make operator
                </Button>
              )}
              <Button
                size="sm"
                variant="outline"
                onClick={() => setAsking({ action: "kick", player: player.name })}
              >
                <LogOut /> Kick
              </Button>
              <Button
                size="sm"
                variant="destructive-outline"
                onClick={() => setAsking({ action: "ban", player: player.name })}
              >
                <Ban /> Ban
              </Button>
            </PlayerRow>
          ))
        )}
      </Group>

      <ListGroup
        title="Operators"
        hint="Operators can use every command, like /gamemode and /tp."
        empty="No operators yet."
        players={p.ops}
        addLabel="Make operator"
        onAdd={(name) => act("op", name)}
        remove={{
          label: "Remove",
          icon: <X />,
          run: (name) => act("deop", name),
          busy: (n) => isBusy("deop", n),
        }}
      />
      <ListGroup
        title="Whitelist"
        hint="When the whitelist is on (in Settings), only these players can join."
        empty="Nobody is on the whitelist."
        players={p.whitelist}
        addLabel="Add"
        onAdd={(name) => act("whitelist-add", name)}
        remove={{
          label: "Remove",
          icon: <X />,
          run: (name) => act("whitelist-remove", name),
          busy: (n) => isBusy("whitelist-remove", n),
        }}
      />
      <ListGroup
        title="Banned"
        empty="Nobody is banned."
        players={p.banned}
        addLabel="Ban"
        onAdd={(name) => {
          setAsking({ action: "ban", player: name });
          return Promise.resolve(true);
        }}
        remove={{
          label: "Unban",
          icon: <Undo2 />,
          run: (name) => act("pardon", name),
          busy: (n) => isBusy("pardon", n),
        }}
      />

      <ReasonDialog
        asking={asking}
        busy={!!asking && isBusy(asking.action, asking.player)}
        onClose={() => setAsking(null)}
        onConfirm={async (reason) => {
          if (asking && (await act(asking.action, asking.player, reason))) setAsking(null);
        }}
      />
    </div>
  );
}

function ListGroup({
  title,
  hint,
  empty,
  players,
  addLabel,
  onAdd,
  remove,
}: {
  title: string;
  hint?: string;
  empty: string;
  players: Player[];
  addLabel: string;
  onAdd: (name: string) => Promise<boolean>;
  remove: { label: string; icon: ReactNode; run: (name: string) => unknown; busy: (name: string) => boolean };
}) {
  const [name, setName] = useState("");
  const [adding, setAdding] = useState(false);
  const valid = NAME.test(name);
  return (
    <Group title={title} hint={hint}>
      {players.length === 0 ? (
        <Empty>{empty}</Empty>
      ) : (
        players.map((player) => (
          <PlayerRow key={player.name} player={player}>
            <Button
              size="sm"
              variant="ghost"
              disabled={remove.busy(player.name)}
              onClick={() => remove.run(player.name)}
            >
              {remove.icon} {remove.label}
            </Button>
          </PlayerRow>
        ))
      )}
      <form
        className="flex items-center gap-2 px-4 py-3"
        onSubmit={async (e) => {
          e.preventDefault();
          if (!valid || adding) return;
          setAdding(true);
          if (await onAdd(name)) setName("");
          setAdding(false);
        }}
      >
        <Input
          aria-label={`${addLabel}: player name`}
          placeholder="Player name"
          value={name}
          maxLength={16}
          spellCheck={false}
          onChange={(e) => setName(e.target.value.trim())}
        />
        <Button size="sm" type="submit" variant="outline" disabled={!valid || adding}>
          <Plus /> {addLabel}
        </Button>
      </form>
    </Group>
  );
}

function PlayerRow({ player, op, children }: { player: Player; op?: boolean; children: ReactNode }) {
  return (
    <div className="flex items-center gap-3 px-4 py-2.5">
      <span
        aria-hidden
        className="flex size-8 shrink-0 items-center justify-center rounded-md bg-muted font-semibold text-muted-foreground text-sm"
      >
        {player.name[0]?.toUpperCase()}
      </span>
      <div className="flex min-w-0 flex-1 flex-col">
        <span className="flex items-center gap-2 font-medium text-sm">
          {player.name}
          {op && <Badge variant="secondary">Operator</Badge>}
        </span>
        {player.reason && <span className="truncate text-muted-foreground text-xs">{player.reason}</span>}
      </div>
      <div className="flex gap-1.5">{children}</div>
    </div>
  );
}

function ReasonDialog({
  asking,
  busy,
  onClose,
  onConfirm,
}: {
  asking: { action: "kick" | "ban"; player: string } | null;
  busy: boolean;
  onClose: () => void;
  onConfirm: (reason: string) => void;
}) {
  const [reason, setReason] = useState("");
  const verb = asking?.action === "ban" ? "Ban" : "Kick";
  return (
    <Dialog
      open={!!asking}
      onOpenChange={(open) => {
        if (!open && !busy) {
          onClose();
          setReason("");
        }
      }}
    >
      <DialogPopup>
        <DialogHeader>
          <DialogTitle>
            {verb} {asking?.player}?
          </DialogTitle>
          <DialogDescription>
            {asking?.action === "ban"
              ? "They are disconnected and can't join again until you unban them."
              : "They are disconnected but can join again."}
          </DialogDescription>
        </DialogHeader>
        <DialogPanel>
          <Input
            autoFocus
            aria-label="Reason"
            placeholder="Reason (optional, shown to them)"
            value={reason}
            maxLength={200}
            onChange={(e) => setReason(e.target.value)}
          />
        </DialogPanel>
        <DialogFooter>
          <Button variant="ghost" disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="destructive"
            disabled={busy}
            onClick={() => {
              onConfirm(reason.trim());
              setReason("");
            }}
          >
            {verb}
          </Button>
        </DialogFooter>
      </DialogPopup>
    </Dialog>
  );
}

function Group({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <div className="flex flex-col gap-0.5 px-1">
        <h2 className="font-medium text-muted-foreground text-xs uppercase tracking-wide">{title}</h2>
        {hint && <p className="text-muted-foreground text-xs">{hint}</p>}
      </div>
      <div className="divide-y rounded-xl border bg-card">{children}</div>
    </section>
  );
}

function Empty({ children }: { children: ReactNode }) {
  return <p className="px-4 py-3 text-muted-foreground text-sm">{children}</p>;
}
