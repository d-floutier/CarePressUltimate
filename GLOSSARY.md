# CarePress — Maintenance WordPress

Maintenance récurrente des sites WordPress des clients, exécutée à distance par SSH et WP-CLI depuis l'app macOS `wp-maint`, puis restituée au client sous forme de rapport et de mail.

## Language

### Sites

**Site**:
Un site WordPress client enregistré dans `config/sites.conf`, avec ses accès SSH, son chemin WordPress et ses options (sauvegarde, purge du cache).
_Avoid_: client (désigne la personne, pas le site), projet

### Maintenance

**Maintenance run**:
Une exécution complète de la procédure de maintenance sur un Site : connexion, état BEFORE, sauvegarde, mises à jour, purge du cache, état AFTER, rapport et brouillon de mail.
_Avoid_: job, exécution, maintenance (seul)

**Dry run**:
Un Maintenance run en lecture seule : les Steps de lecture s'exécutent réellement sur le Site, les Steps d'écriture sont seulement journalisés comme « serait exécutée ». Ne produit ni rapport, ni mail, ni entrée d'historique.
_Avoid_: simulation, test run

**Step**:
Une étape nommée d'un Maintenance run, marquée lecture ou écriture selon qu'elle modifie le Site.
_Avoid_: phase, tâche

**Outcome**:
L'issue d'un Maintenance run : `succeeded`, `warnings`, `failed` (avec le Step en cause) ou `cancelled`.
_Avoid_: statut, résultat, success

**Warning**:
Un problème non bloquant d'un Maintenance run réussi, par exemple un plugin ou thème resté non mis à jour, ou un plugin de sauvegarde ou de cache absent.
_Avoid_: erreur, échec (réservés à un Outcome `failed`)

**Backup**:
La sauvegarde UpdraftPlus lancée avant toute mise à jour. Si elle est activée et échoue, le Maintenance run s'arrête en `failed` avant de modifier le Site.
_Avoid_: snapshot, export

### Restitution

**Report**:
La page HTML qui récapitule un Maintenance run pour le client : versions avant et après, éléments mis à jour, échecs. Marquée « interrompu » si le run s'est arrêté après le début des mises à jour.
_Avoid_: log (le log est la trace technique, pas le Report)

**Mail draft**:
Le brouillon de mail au client généré à la fin d'un Maintenance run réussi, ouvert ensuite dans Mail.app.
_Avoid_: email, notification
