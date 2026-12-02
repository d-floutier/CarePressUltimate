# CarePress

Maintenance récurrente des sites WordPress de mes clients, depuis une app macOS (`wp-maint/`, Tauri 2 + React) qui pilote WP-CLI par SSH. Le vocabulaire du domaine est dans [GLOSSARY.md](GLOSSARY.md), les règles de code dans [CODING_STANDARDS.md](CODING_STANDARDS.md).

## Démarrer

```sh
npm ci                      # outillage (Sandcastle, hook pre-commit)
npm --prefix wp-maint ci    # l'app
cp config/sites.conf.example config/sites.conf   # puis vos vrais sites — ce fichier n'est jamais commité
npm run check               # vérification TypeScript + cargo test
```

L'app lit sa configuration dans `~/wp-maintenance/config/sites.conf` (ou `$WP_MAINT_DIR/config/sites.conf`). Le script `bin/wp-maintenance.sh`, en ligne de commande, lit `config/sites.conf` dans ce repo.

## Usine à agents

Deux façons de confier un ticket à un agent.

### En local : `npm run sandcastle`

Un agent traite une par une les issues libellées `ready-for-agent`, dans le bac à sable `seatbelt` de macOS, puis fusionne son travail dans la branche courante. Configuration : `.sandcastle/main.ts` et `.sandcastle/prompt.md`.

Une fois : `cp .sandcastle/.env.example .sandcastle/.env`, puis remplir `CLAUDE_CODE_OAUTH_TOKEN` (obtenu avec `claude setup-token`) et `GH_TOKEN` (un token GitHub à grain fin, avec Issues en lecture et écriture).

### Sur GitHub Actions : les libellés `agent:*`

| Libellé | Sur | Workflow | Ce qu'il fait |
| --- | --- | --- | --- |
| `agent:explore` | issue | `agent-explore.yml` | Lit le lot d'issues et le code, commente chaque issue, ferme les doublons. N'écrit pas de code. |
| `agent:implement` | issue | `agent-implement.yml` | Implémente l'issue et ouvre une PR en brouillon. |
| `agent:review` | PR | `agent-review.yml` | Relit la PR (standards + ticket), corrige ce qu'il peut, commente le reste, passe la PR en « ready ». |
| `agent:implement-spec` | issue (spec) | `agent-implement-spec.yml` | Découpe le spec en tickets, puis les implémente un par un, chacun dans sa PR. Aussi lançable avec « Run workflow ». |

Les agents tournent sur `macos-latest`, sans bac à sable : seul un collaborateur peut poser ces libellés, et l'agent ne lit que les commentaires des collaborateurs. Le repo étant public, ne libellez jamais l'issue d'un inconnu sans l'avoir relue.

Une fois, dans les secrets du repo (Settings → Secrets and variables → Actions) :

- `CLAUDE_CODE_OAUTH_TOKEN` : obtenu avec `claude setup-token` ;
- `FACTORY_PAT` : un token GitHub à grain fin limité à ce repo, avec Issues, Pull requests, Contents, Workflows et Actions en lecture et écriture.

Chaque commit, humain ou agent, passe par le hook pre-commit (`scripts/pre-commit.sh`) : vérification TypeScript de `wp-maint` et `cargo test`.
