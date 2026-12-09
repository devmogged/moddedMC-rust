import "@fontsource/pixelify-sans/latin-500.css";
import "@fontsource/pixelify-sans/latin-700.css";
import { useEffect, useRef, useState } from "react";
import banner from "~/assets/intro-banner.png";
import pumpkin from "~/assets/intro-pumpkin.svg";
import { api } from "~/api";
import { formatBytes } from "~/lib/hooks";
import { getSettings } from "~/settings";

const inTauri = "__TAURI_INTERNALS__" in window;
/** Long enough for the intro to play once, short enough not to get in the way. */
const MIN_INTRO_MS = 2100;

export type LaunchResult = { runtime: string | null; notice: string | null };

/**
 * The launch screen: the logo animates in while a bar along the bottom checks for an app update,
 * installs or updates the server files, and starts this PC's agent. Then it hands over.
 */
export function Launch({ onDone }: { onDone: (result: LaunchResult) => void }) {
  const [step, setStep] = useState("Starting");
  const [progress, setProgress] = useState<number | null>(null);
  const [leaving, setLeaving] = useState(false);
  const started = useRef(false);

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    const intro = new Promise((r) => setTimeout(r, getSettings().reduceMotion ? 0 : MIN_INTRO_MS));
    (async () => {
      const result = await run(setStep, setProgress);
      await intro;
      setLeaving(true);
      setTimeout(() => onDone(result), getSettings().reduceMotion ? 0 : 280);
    })();
  }, [onDone]);

  return (
    <div
      data-tauri-drag-region
      className={`fixed inset-0 z-50 flex flex-col items-center justify-center bg-background font-pixel transition-opacity duration-300 ${leaving ? "opacity-0" : ""}`}
    >
      <div data-tauri-drag-region className="flex flex-col items-center gap-5">
        {/* The pumpkin lands, then the MODDED banner slams onto it and the pumpkin takes the hit. */}
        <div className="relative size-44">
          <div className="absolute inset-0 animate-[launch-glow_2.4s_ease-in-out_infinite] rounded-full bg-primary/30 blur-3xl" />
          <div className="absolute inset-0 animate-[launch-shake_320ms_ease-out_1100ms_both]">
            <img
              src={pumpkin}
              alt=""
              draggable={false}
              className="absolute inset-0 size-full animate-[launch-drop_700ms_cubic-bezier(0.34,1.56,0.64,1)_both]"
            />
            <div className="absolute inset-x-6 bottom-6 h-6 animate-[launch-dust_500ms_ease-out_1100ms_both] rounded-full bg-white/50 blur-md" />
            <img
              src={banner}
              alt="moddedMC"
              draggable={false}
              className="absolute inset-0 size-full animate-[launch-slam_380ms_cubic-bezier(0.5,0,0.75,0)_720ms_both]"
            />
          </div>
        </div>
        <div className="animate-[launch-fade_600ms_ease-out_1300ms_both] text-center">
          <div className="font-bold text-3xl dark:[text-shadow:3px_3px_0_rgb(0_0_0/0.5)]">moddedMC</div>
          <div className="text-muted-foreground text-sm">Modded Minecraft, fast.</div>
        </div>
        <BlockBar step={step} progress={progress} />
      </div>
    </div>
  );
}

const BLOCKS = 20;

/** A chunky, bevelled bar that fills one block at a time; with no progress known, a light chases along it. */
function BlockBar({ step, progress }: { step: string; progress: number | null }) {
  const lit = progress === null ? 0 : Math.floor(progress * BLOCKS);
  return (
    <div
      className="mt-6 flex w-[min(440px,calc(100vw-32px))] animate-[launch-fade_600ms_ease-out_1300ms_both] flex-col gap-2 font-medium text-base dark:[text-shadow:2px_2px_0_rgb(0_0_0/0.45)]"
      role="progressbar"
      aria-label={step}
      aria-valuenow={progress === null ? undefined : Math.round(progress * 100)}
    >
      <div className="flex justify-between gap-4 text-foreground/85">
        <span className="truncate">{step}</span>
        {progress !== null && (
          <span className="text-primary tabular-nums">{Math.round(progress * 100)}%</span>
        )}
      </div>
      <div className="grid grid-cols-[repeat(20,1fr)] gap-[3px] border-2 border-black bg-[#373737] p-1 shadow-[inset_3px_3px_0_#1c1c1c,inset_-3px_-3px_0_#6b6b6b]">
        {Array.from({ length: BLOCKS }, (_, i) => (
          <div
            key={i}
            className={`h-5 ${
              i < lit
                ? "bg-primary shadow-[inset_0_3px_0_rgb(255_255_255/0.35),inset_0_-3px_0_rgb(0_0_0/0.3)]"
                : "bg-black/45 shadow-[inset_0_2px_0_rgb(0_0_0/0.4)]"
            } ${i === lit - 1 && progress !== null && progress < 1 ? "animate-pulse" : ""}`}
            style={
              progress === null
                ? { animation: `launch-chase 1.2s steps(1) ${(i * 1200) / BLOCKS}ms infinite` }
                : undefined
            }
          />
        ))}
      </div>
    </div>
  );
}

async function run(
  setStep: (s: string) => void,
  setProgress: (p: number | null) => void,
): Promise<LaunchResult> {
  if (!inTauri) {
    // Dev preview of a first install: open the app with ?launch-demo.
    if (import.meta.env.DEV && location.search.includes("launch-demo")) {
      const total = 48_000_000;
      for (let got = 0; got <= total; got += 600_000) {
        setStep(`Downloading the server · ${formatBytes(got)} of ${formatBytes(total)}`);
        setProgress(got / total);
        await new Promise((r) => setTimeout(r, 60));
      }
      setProgress(null);
      setStep("Starting the agent");
      await new Promise((r) => setTimeout(r, 1500));
    }
    return { runtime: null, notice: null };
  }

  const autoUpdate = getSettings().autoUpdate;
  if (autoUpdate) {
    setStep("Checking for updates");
    try {
      const { check } = await import("@tauri-apps/plugin-updater");
      const update = await check();
      if (update) {
        setStep(`Updating moddedMC to ${update.version}`);
        let total = 0;
        let got = 0;
        await update.downloadAndInstall((e) => {
          if (e.event === "Started") total = e.data.contentLength ?? 0;
          if (e.event === "Progress") {
            got += e.data.chunkLength;
            if (total) setProgress(got / total);
          }
        });
        const { relaunch } = await import("@tauri-apps/plugin-process");
        await relaunch();
      }
    } catch {
      // No release yet, or offline: carry on with this version.
    }
    setProgress(null);
  }

  setStep("Checking server files");
  let runtime: string | null = null;
  let notice: string | null = null;
  try {
    const status = await api.runtimeStatus();
    runtime = status.installed;
    // A first install always runs; updating an existing one follows the launch-update setting.
    if (status.latest && status.latest !== status.installed && (autoUpdate || !status.installed)) {
      setStep(status.installed ? `Updating server files to ${status.latest}` : "Installing server files");
      const off = await api.onRuntimeProgress((e) => {
        setStep(
          `${status.installed ? "Updating" : "Downloading"} the ${e.role} · ${formatBytes(e.received)} of ${formatBytes(e.total)}`,
        );
        setProgress(e.total ? e.received / e.total : null);
      });
      try {
        runtime = await api.installRuntime();
      } finally {
        off();
        setProgress(null);
      }
    } else if (!status.installed) {
      notice = `Server files aren't installed: ${status.error ?? "no release found"}`;
    }
  } catch (err) {
    notice = `Couldn't set up the server files: ${err instanceof Error ? err.message : String(err)}`;
  }

  if (runtime) {
    setStep("Starting the agent");
    try {
      await api.ensureAgent();
    } catch (err) {
      notice = err instanceof Error ? err.message : String(err);
    }
  }
  setStep("Ready");
  return { runtime, notice };
}
