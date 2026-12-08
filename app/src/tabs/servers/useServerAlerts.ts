import { useEffect, useRef } from "react";
import { api, type Device, type ServerInfo } from "~/api";
import { notify } from "~/lib/notify";

/**
 * Desktop notifications for things that go wrong while nobody is looking: a server crashing,
 * and a scheduled backup failing. The first poll only records state, so opening the app
 * doesn't announce old crashes.
 */
export function useServerAlerts(all: { device: Device; server: ServerInfo }[]) {
  const states = useRef(new Map<string, ServerInfo["state"]>());
  useEffect(() => {
    for (const { device, server } of all) {
      if (server.external) continue;
      const key = `${device.id}/${server.name}`;
      const before = states.current.get(key);
      states.current.set(key, server.state);
      if (before && before !== "crashed" && server.state === "crashed")
        notify(`${server.name} crashed`, `On ${device.name}. Open moddedMC to see its console.`);
    }
  }, [all]);

  // Backups run on the agent's schedule; check each managed server's last result every minute.
  const managed = all
    .filter(({ server }) => !server.external)
    .map(({ device, server }) => `${device.id}\t${server.name}\t${device.name}`)
    .join("\n");
  const lastRuns = useRef(new Map<string, string | null>());
  useEffect(() => {
    if (!managed) return;
    const check = () => {
      for (const line of managed.split("\n")) {
        const [device, server, deviceName] = line.split("\t");
        api.backupSchedule(device, server).then(
          (schedule) => {
            const key = `${device}/${server}`;
            const run = schedule?.last_run ?? null;
            const seen = lastRuns.current.has(key);
            const before = lastRuns.current.get(key);
            lastRuns.current.set(key, run);
            if (seen && run && run !== before && schedule?.last_error)
              notify(`Backup of ${server} failed`, `On ${deviceName}: ${schedule.last_error}`);
          },
          () => {},
        );
      }
    };
    check();
    const timer = window.setInterval(check, 60_000);
    return () => window.clearInterval(timer);
  }, [managed]);
}
