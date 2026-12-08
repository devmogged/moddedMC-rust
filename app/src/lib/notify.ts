import { getSettings } from "~/settings";

const inTauri = "__TAURI_INTERNALS__" in window;

/** A desktop notification, if the user allows them here and in the OS. */
export async function notify(title: string, body: string) {
  if (!getSettings().notifications) return;
  if (!inTauri) {
    console.info(`[notification] ${title}: ${body}`);
    return;
  }
  const { isPermissionGranted, requestPermission, sendNotification } =
    await import("@tauri-apps/plugin-notification");
  if (!(await isPermissionGranted()) && (await requestPermission()) !== "granted") return;
  sendNotification({ title, body });
}
