// Top-level entry point for `benchmarks/algorithm` suites.
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArguments, renderMarkdownReport, runAlgorithmBenchmark } from "./algorithm/run.mjs";

export { parseArguments, renderMarkdownReport, runAlgorithmBenchmark };

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const options = parseArguments(process.argv.slice(2));
  const report = runAlgorithmBenchmark(options);
  console.log(renderMarkdownReport(report));
}
