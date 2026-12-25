import { execFile } from "node:child_process";
import { homedir } from "node:os";
import { join } from "node:path";
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";

type Event = Record<string, unknown>;

const REPORT_TIMEOUT_MS = 2_000;
const SHUTDOWN_TIMEOUT_MS = 1_000;
const ANSWER_TIMEOUT_MS = 15_000;
const WATCHED = new Set(["bash", "write"]);

function run(args: string[], event: Event, timeout: number): Promise<string> {
	const programs = ["senpai", join(homedir(), ".cargo/bin/senpai"), join(homedir(), ".local/bin/senpai")];
	const attempt = (program: string) => new Promise<string>((resolve, reject) => {
		const child = execFile(program, args, { timeout }, (error, stdout) => (error ? reject(error) : resolve(stdout)));
		child.stdin?.on("error", () => {});
		child.stdin?.end(JSON.stringify(event));
	});
	const tryNext = ([program, ...others]: string[]): Promise<string> => attempt(program).catch((error) => {
		if (error.code !== "ENOENT" || others.length === 0) throw error;
		return tryNext(others);
	});
	return tryNext(programs);
}

function message(error: unknown): string {
	return error instanceof Error ? error.message.split("\n")[0] : String(error);
}

export default function senpai(pi: ExtensionAPI) {
	let waiting: Event | undefined;
	let sending: Promise<void> | undefined;

	const from = (ctx: ExtensionContext, event: string, more: Event = {}): Event =>
		({ event, session: ctx.sessionManager.getSessionId(), cwd: ctx.cwd, ...more });

	async function sendWaiting() {
		while (waiting !== undefined) {
			const event = waiting;
			waiting = undefined;
			// The list of agents is not worth a warning in the chat.
			await run(["session", "report", "pi"], event, REPORT_TIMEOUT_MS).catch(() => {});
		}
		sending = undefined;
	}

	// One at a time, so an old state never overwrites a newer one.
	function report(ctx: ExtensionContext, event: string, more: Event = {}): Promise<void> {
		waiting = from(ctx, event, more);
		sending ??= sendWaiting();
		return sending;
	}

	async function tell(ctx: ExtensionContext, event: string, more: Event = {}) {
		try {
			const { context } = JSON.parse(await run(["session", "hook", "pi"], from(ctx, event, more), ANSWER_TIMEOUT_MS));
			if (context) pi.sendMessage({ customType: "senpai", content: context, display: true }, { deliverAs: "steer" });
		} catch (error) {
			if (ctx.hasUI) ctx.ui.notify(`senpai session hook: ${message(error)}`, "warning");
		}
	}

	async function questionAbout(ctx: ExtensionContext, input: { command: string }): Promise<string | undefined> {
		try {
			return JSON.parse(await run(["guard", "pi"], from(ctx, "tool_call", { tool: "bash", input }), ANSWER_TIMEOUT_MS)).ask;
		} catch (error) {
			return `senpai could not check this command, so look at it yourself (${message(error)})`;
		}
	}

	pi.on("session_start", async (event, ctx) => {
		void report(ctx, "session_start", { reason: event.reason });
		await tell(ctx, "session_start", { reason: event.reason });
	});
	pi.on("session_compact", (_event, ctx) => tell(ctx, "session_compact"));
	pi.on("tool_call", async (event, ctx) => {
		if (event.toolName !== "bash") return;
		const question = await questionAbout(ctx, event.input as { command: string });
		if (!question) return;
		if (ctx.hasUI && (await ctx.ui.confirm("Run this command?", `${event.input.command}\n\n${question}`))) return;
		return { block: true, reason: `the person did not approve this command: ${question}` };
	});
	pi.on("tool_result", async (event, ctx) => {
		if (!WATCHED.has(event.toolName)) return;
		await tell(ctx, "tool_result", { percent: ctx.getContextUsage()?.percent ?? undefined });
	});
	pi.on("agent_start", (_event, ctx) => { void report(ctx, "agent_start"); });
	pi.on("agent_settled", (_event, ctx) => { void report(ctx, "agent_settled"); });
	pi.on("ui_prompt_start", (_event, ctx) => { void report(ctx, "ui_prompt_start"); });
	pi.on("ui_prompt_end", (_event, ctx) => { void report(ctx, "ui_prompt_end", { idle: ctx.isIdle() }); });
	pi.on("session_shutdown", async (event, ctx) => {
		const limit = new Promise<void>((resolve) => { setTimeout(resolve, SHUTDOWN_TIMEOUT_MS).unref(); });
		await Promise.race([report(ctx, "session_shutdown", { reason: event.reason }), limit]);
	});
}
