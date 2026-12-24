import { execFile } from "node:child_process";
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";

const REPORT_TIMEOUT_MS = 2_000;
const SHUTDOWN_TIMEOUT_MS = 1_000;

function send(input: string): Promise<void> {
	return new Promise((resolve) => {
		try {
			const child = execFile("senpai", ["session", "report", "pi"], { timeout: REPORT_TIMEOUT_MS }, () => resolve());
			child.stdin?.on("error", () => {});
			child.stdin?.end(input);
		} catch {
			resolve();
		}
	});
}

export default function senpaiReport(pi: ExtensionAPI) {
	let waiting: string | undefined;
	let sending: Promise<void> | undefined;

	async function sendWaiting() {
		while (waiting !== undefined) {
			const input = waiting;
			waiting = undefined;
			await send(input);
		}
		sending = undefined;
	}

	// One at a time, so an old state never overwrites a newer one. A failure
	// stays silent, because the list of agents is not worth a warning in the chat.
	function report(ctx: ExtensionContext, event: string, more: Record<string, unknown> = {}): Promise<void> {
		waiting = JSON.stringify({ event, session: ctx.sessionManager.getSessionId(), cwd: ctx.cwd, ...more });
		sending ??= sendWaiting();
		return sending;
	}

	pi.on("session_start", (event, ctx) => { void report(ctx, "session_start", { reason: event.reason }); });
	pi.on("agent_start", (_event, ctx) => { void report(ctx, "agent_start"); });
	pi.on("agent_settled", (_event, ctx) => { void report(ctx, "agent_settled"); });
	pi.on("ui_prompt_start", (_event, ctx) => { void report(ctx, "ui_prompt_start"); });
	pi.on("ui_prompt_end", (_event, ctx) => { void report(ctx, "ui_prompt_end", { idle: ctx.isIdle() }); });
	pi.on("session_shutdown", async (event, ctx) => {
		const limit = new Promise<void>((resolve) => { setTimeout(resolve, SHUTDOWN_TIMEOUT_MS).unref(); });
		await Promise.race([report(ctx, "session_shutdown", { reason: event.reason }), limit]);
	});
}
