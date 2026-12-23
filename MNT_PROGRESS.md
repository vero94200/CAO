# CADCraft TERRASSEMENT — progression MNT

## Commandes disponibles dans le moteur

- `MNT`: crée une surface TIN de Delaunay à partir de coordonnées XYZ fournies dans le paramètre `points`.
- `MNTIMPORT`: importe le contenu texte CSV/TXT fourni dans le paramètre `data`, crée les entités POINT et la surface TIN.
- `MNTCONTOURS`: lit les entités 3DFACE triangulaires du Model Space et génère des entités LINE aux altitudes régulièrement espacées. Paramètre requis : `interval` strictement positif.

## Limites actuelles

- `MNTCONTOURS` produit des segments indépendants, pas encore des polylignes de niveau assemblées.
- Les triangles coplanaires exactement sur un niveau sont ignorés par la règle de franchissement demi-ouverte afin d'éviter les doublons sur les arêtes partagées.
- Les limites de surface et les lignes de rupture ne sont pas encore intégrées à la triangulation. Elles constituent la prochaine étape géométrique : triangulation contrainte, puis découpage exact par contour.
- L'importateur reçoit encore le contenu du fichier en paramètre ; le sélecteur de fichier de l'interface reste à raccorder.

## Vérification

Le code a été modifié dans `crates/engine/src/cmd/terrain.rs` et la commande est ajoutée au registre via `terrain::specs()` déjà présent dans `crates/engine/src/cmd.rs`.
La compilation Cargo n'a pas été exécutée dans cet environnement (Cargo absent).

## Version 5 – boundary clipping prototype

- Added the `MNTBOUNDARY` command under `Terrassement > MNT > Set boundary`.
- The command accepts an XY polygon, validates it, and clips existing model-space 3DFACE terrain triangles against a **convex** boundary.
- New vertices are interpolated in Z on the source triangle plane; clipped polygons are triangulated back into 3DFACE entities.
- Added unit tests for clipping and rejection of concave boundaries.
- Limitation: this first clipping implementation intentionally supports convex simple polygons only. Concave/multipart boundaries and constrained breakline insertion remain future work.
- Build/test status: not run in this environment because the Rust/Cargo toolchain is unavailable.
