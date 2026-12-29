/**
 * Stages the Python NQL runtime for the tests that run the Python implementation
 * through Pyodide (tests/support/pyodideBridge.mjs): the `nql` package, the
 * sample catalog and `lark` in .generated/python. The site itself does not use
 * Python; stage-assets.mjs builds the Rust compiler it runs.
 */

import { spawnSync } from "node:child_process";
import { cp, mkdir, readdir, rm, stat } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const scriptDirectory = path.dirname(fileURLToPath(import.meta.url));
const webDirectory = path.resolve(scriptDirectory, "..");
const repoDirectory = path.resolve(webDirectory, "..");
const pythonSourceDirectory = path.join(repoDirectory, "python");
const stagingPythonDirectory = path.join(webDirectory, ".generated", "python");
const uvCacheDirectory = path.join(webDirectory, ".generated", "uv-cache");

await stagePythonRuntime();

console.log("Staged the Python runtime in .generated/python for the tests");

async function stagePythonRuntime() {
  await rm(stagingPythonDirectory, { recursive: true, force: true });
  await mkdir(stagingPythonDirectory, { recursive: true });

  await copyDirectory(
    path.join(pythonSourceDirectory, "nql"),
    path.join(stagingPythonDirectory, "nql"),
  );

  await cp(
    path.join(webDirectory, "python", "sample_catalog.py"),
    path.join(stagingPythonDirectory, "sample_catalog.py"),
  );

  const larkPackageDirectory = await findPythonPackageDirectory("lark");
  const sitePackagesDirectory = path.dirname(larkPackageDirectory);
  await copyDirectory(larkPackageDirectory, path.join(stagingPythonDirectory, "lark"));

  const larkMetadataDirectory = await findLarkMetadataDirectory(sitePackagesDirectory);
  if (larkMetadataDirectory) {
    await copyDirectory(
      larkMetadataDirectory,
      path.join(stagingPythonDirectory, path.basename(larkMetadataDirectory)),
    );
  }
}

async function copyDirectory(source, destination) {
  await cp(source, destination, {
    recursive: true,
    force: true,
    filter: (sourcePath) => !sourcePath.endsWith("__pycache__"),
  });
}

async function findPythonPackageDirectory(packageName) {
  const overridePath = process.env.NQL_WEB_LARK_PATH;
  if (packageName === "lark" && overridePath) {
    if (await isDirectory(overridePath)) {
      return overridePath;
    }
    throw new Error(`NQL_WEB_LARK_PATH is not a directory: ${overridePath}`);
  }

  const installedPackageDirectory = await findInstalledPackageDirectory(packageName);
  if (installedPackageDirectory) {
    return installedPackageDirectory;
  }

  const result = spawnSync(
    "uv",
    [
      "run",
      "--no-sync",
      "python",
      "-c",
      `import pathlib, ${packageName}; print(pathlib.Path(${packageName}.__file__).parent)`,
    ],
    {
      cwd: pythonSourceDirectory,
      encoding: "utf8",
      env: {
        ...process.env,
        UV_CACHE_DIR: uvCacheDirectory,
      },
    },
  );

  if (result.status !== 0) {
    throw new Error(
      [
        `Could not locate Python package ${packageName}.`,
        "Run `cd ../python && uv sync --extra dev`, then retry.",
        result.stderr.trim(),
      ]
        .filter(Boolean)
        .join("\n"),
    );
  }

  return result.stdout.trim();
}

async function findInstalledPackageDirectory(packageName) {
  const virtualEnvironmentDirectory = path.join(pythonSourceDirectory, ".venv");
  if (!(await isDirectory(virtualEnvironmentDirectory))) {
    return null;
  }

  const libDirectory = path.join(virtualEnvironmentDirectory, "lib");
  const pythonVersions = await safeReaddir(libDirectory);
  for (const pythonVersion of pythonVersions) {
    const packageDirectory = path.join(
      libDirectory,
      pythonVersion,
      "site-packages",
      packageName,
    );
    if (await isDirectory(packageDirectory)) {
      return packageDirectory;
    }
  }

  return null;
}

async function findLarkMetadataDirectory(sitePackagesDirectory) {
  const metadataDirectoryNames = (await safeReaddir(sitePackagesDirectory)).filter(
    (entry) =>
      (entry.startsWith("lark-") || entry.startsWith("lark_parser-")) &&
      entry.endsWith(".dist-info"),
  );

  for (const metadataDirectoryName of metadataDirectoryNames) {
    const metadataDirectory = path.join(sitePackagesDirectory, metadataDirectoryName);
    if (await isDirectory(metadataDirectory)) {
      return metadataDirectory;
    }
  }

  return null;
}

async function isDirectory(candidatePath) {
  try {
    return (await stat(candidatePath)).isDirectory();
  } catch {
    return false;
  }
}

async function safeReaddir(directory) {
  try {
    return await readdir(directory);
  } catch {
    return [];
  }
}
