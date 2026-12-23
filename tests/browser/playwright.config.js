import { defineConfig , devices } from "@playwright/test";

export default defineConfig( {
     testDir: "." ,
     testMatch: "*.spec.js",
     fullyParallel: true,
     // Each worker has a host and a browser of its own.
     workers: 3,
     // Long, because a browser can take that long to start on a busy machine.
     timeout: 30_000,
     reporter: "list",
     projects: [
          { name: "chromium" , use: { ...devices[ "Desktop Chrome" ] } },
          { name: "firefox" , use: { ...devices[ "Desktop Firefox" ] } },
          { name: "webkit" , use: { ...devices[ "Desktop Safari" ] } },
     ],
} );
