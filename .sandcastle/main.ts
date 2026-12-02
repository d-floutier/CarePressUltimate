import { run, claudeCode } from "@ai-hero/sandcastle";
import { seatbelt } from "@ai-hero/sandcastle/sandboxes/seatbelt";

// La boucle locale (elle remplace ralph/) : un agent prend les issues
// libellées `ready-for-agent` une par une, les implémente et les ferme.
// Lancement : npm run sandcastle
//
// seatbelt est le bac à sable natif de macOS 14+ : rien à installer, et Rust,
// Tauri et Node tournent avec la toolchain du Mac.

await run({
  name: "worker",
  sandbox: seatbelt(),
  agent: claudeCode("claude-opus-5-5"),
  promptFile: "./.sandcastle/prompt.md",

  // Une issue par itération.
  maxIterations: 3,

  // L'agent travaille sur une branche temporaire, fusionnée dans HEAD à la fin.
  branchStrategy: { type: "merge-to-head" },

  // Les deux node_modules (outillage à la racine, app dans wp-maint/) sont
  // copiés depuis le Mac pour démarrer vite. `npm ci` reste un filet de
  // sécurité. Le dossier target/ de Rust n'est pas copié (trop gros) : le
  // premier `cargo test` de la session recompile.
  copyToWorktree: ["node_modules", "wp-maint/node_modules"],
  hooks: {
    sandbox: {
      onSandboxReady: [
        { command: "npm ci" },
        { command: "npm --prefix wp-maint ci" },
      ],
    },
  },
});
