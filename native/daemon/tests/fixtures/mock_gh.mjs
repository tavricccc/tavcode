#!/usr/bin/env node
/** Answers like the GitHub CLI, from `gh.json` in the current folder. */
import { readFileSync } from "node:fs";

const { runs = [], log = "", error } = JSON.parse(readFileSync("gh.json", "utf8"));
if (error) {
  console.error(error);
  process.exit(4);
}
const [, command] = process.argv.slice(2);
process.stdout.write(command === "list" ? JSON.stringify(runs) : log);
