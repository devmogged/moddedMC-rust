import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

// PyYAML is available on Ubuntu runners. Compose keeps source locations (for
// version and credential comments) and avoids YAML 1.1 turning "on" into true.
const parser = `import json, sys, yaml
from yaml.nodes import MappingNode, SequenceNode

def encode(node):
    if isinstance(node, MappingNode):
        value = {}
        for key, child in node.value:
            if key.value in value:
                raise ValueError("duplicate YAML key: " + key.value)
            value[key.value] = encode(child)
    elif isinstance(node, SequenceNode):
        value = [encode(child) for child in node.value]
    else:
        value = node.value
    return {"value": value, "line": node.start_mark.line, "end": node.end_mark.line}

print(json.dumps(encode(yaml.compose(sys.stdin.read(), Loader=yaml.SafeLoader))))
`;

const val = (node) => node?.value;
const mapping = (node) => val(node) && typeof val(node) === "object" && !Array.isArray(val(node));
const versionComment = /[ \t]+#\s+(?:action-)?v\d+\.\d+\.\d+(?:[-+][\w.-]+)?(?:\s+#\s*lint-allow: persist-credentials)?\s*$/;
const credentialComment = /(?:^|\s)#\s*lint-allow: persist-credentials\s*$/;
const unsafeRef = /(?:pull_request\.head\b|workflow_run\.head_(?:sha|branch|repository)\b|github\.head_ref\b|(?:^|[^\w])head\.(?:sha|ref)\b|refs\/pull\/)/i;

export function lintWorkflow(path, source) {
  const errors = [];
  const lines = source.split(/\r?\n/);
  let root;
  try {
    root = JSON.parse(execFileSync("python", ["-c", parser], {
      input: source, encoding: "utf8", stdio: ["pipe", "pipe", "pipe"],
    }));
  } catch (error) {
    return [`${path}: invalid YAML or Python/PyYAML unavailable: ${error.stderr?.trim() || error.message}`];
  }
  const report = (node, message) => errors.push(`${path}:${(node?.line ?? 0) + 1}: ${message}`);
  const workflow = val(root);
  if (!mapping(root)) {
    report(root, "expected a workflow mapping");
    return errors;
  }
  const events = val(workflow.on);
  const triggers = Array.isArray(events) ? events.map(val) :
    events && typeof events === "object" ? Object.keys(events) : [events];
  const privileged = triggers.some(event => ["pull_request_target", "workflow_run"].includes(event));
  if (!mapping(workflow.permissions)) report(workflow.permissions, "missing top-level permissions block");
  else if (val(val(workflow.permissions).contents) === "write") {
    report(workflow.permissions, "grant contents: write only to the job that needs it");
  }
  if (!lines.slice(0, workflow.on?.line ?? 0).some(line => /^\s*#\s*\S/.test(line))) {
    report(workflow.on, "missing explanatory workflow header comment");
  }
  function checkUses(uses) {
    if (!uses) return;
    const action = val(uses);
    if (typeof action !== "string") {
      report(uses, "uses must be an action reference");
    } else if (!action.startsWith("./")) {
      if (!/@[0-9a-f]{40}$/i.test(action)) report(uses, "uses must be pinned to a full commit SHA");
      else if (!versionComment.test(lines[uses.line])) report(uses, "pinned uses needs a version comment");
    }
  }
  if (!mapping(workflow.jobs)) {
    report(workflow.jobs, "missing jobs mapping");
    return errors;
  }
  for (const [id, jobNode] of Object.entries(val(workflow.jobs))) {
    const job = val(jobNode);
    if (!mapping(jobNode)) {
      report(jobNode, `${id}: expected a job mapping`);
      continue;
    }
    if (!/^[1-9]\d*$/.test(val(job["timeout-minutes"]) ?? "")) {
      report(jobNode, `${id}: missing positive timeout-minutes`);
    }
    checkUses(job.uses);
    if (privileged && job.uses && val(job.uses).startsWith("./")) {
      report(job.uses, "privileged workflow must not run a local reusable workflow");
    }
    const steps = val(job.steps);
    if (steps !== undefined && !Array.isArray(steps)) {
      report(job.steps, "expected a steps sequence");
      continue;
    }
    for (const stepNode of steps ?? []) {
      const step = val(stepNode);
      if (!mapping(stepNode)) {
        report(stepNode, "expected a step mapping");
        continue;
      }
      checkUses(step.uses);
      if (!/^actions\/checkout@/i.test(val(step.uses) ?? "")) continue;
      const inputs = val(step.with) ?? {};
      // A waiver must be attached to this checkout, not another step or a run script.
      const preceding = lines[stepNode.line - 1] ?? "";
      const indentation = lines[stepNode.line].match(/^\s*/)[0];
      const waiver = [step.uses, inputs["persist-credentials"]].some(node =>
        node && credentialComment.test(lines[node.line])) ||
        preceding.startsWith(indentation + "#") && credentialComment.test(preceding);
      if (val(inputs["persist-credentials"]) !== "false" && !waiver) {
        report(step.uses, "checkout requires persist-credentials: false (or an explicit lint-allow comment)");
      }
      if (privileged) {
        for (const key of ["ref", "repository"]) {
          const input = inputs[key];
          const expression = String(val(input) ?? "").replace(/\[\s*['"]([\w-]+)['"]\s*\]/g, ".$1");
          if (unsafeRef.test(expression)) {
            report(input, "privileged workflow must not check out PR head code");
          }
        }
      }
    }
  }
  return errors;
}

export function lintTrackedPaths(paths) {
  return paths.flatMap(path => {
    if (path.startsWith(".github/pr-assets/")) return [`${path}: attach PR evidence to the PR instead`];
    if (!/\.(?:png|jpe?g|gif|mp4)$/i.test(path)) return [];
    // Real application icons and resource-pack textures are shipped assets.
    if (/(?:^|\/)(?:assets|docs)\//.test(path) ||
        path === "app/app-icon.png" || path.startsWith("app/src-tauri/icons/")) return [];
    return [`${path}: media belongs in assets/ or docs/; attach PR evidence to the PR instead`];
  });
}

export function lintRepository(root) {
  const directory = join(root, ".github", "workflows");
  const errors = readdirSync(directory).filter(name => /\.ya?ml$/i.test(name)).sort().flatMap(name =>
    lintWorkflow(`.github/workflows/${name}`, readFileSync(join(directory, name), "utf8")));
  // The index contains the complete tracked tree, including files outside the diff.
  const paths = execFileSync("git", ["ls-files", "-z"], { cwd: root, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 });
  return [...errors, ...lintTrackedPaths(paths.split("\0").filter(Boolean))];
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const errors = lintRepository(process.cwd());
  if (errors.length) {
    for (const error of errors) console.error(error);
    process.exitCode = 1;
  } else {
    console.log("All workflows and tracked paths pass lint.");
  }
}
