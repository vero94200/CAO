# CADCraft TERRASSEMENT — MNT

## Commandes

- `MNT` : crée une surface triangulée depuis `points: [[x,y,z], ...]`.
- `MNTIMPORT` : lit les lignes topographiques passées dans le paramètre texte `data`, crée les entités `POINT` et la surface en `3DFACE`.

## Formats acceptés par MNTIMPORT

- `X;Y;Z` ou `Numero;X;Y;Z` avec décimales françaises (virgule décimale).
- `X,Y,Z` ou `Numero,X,Y,Z` avec décimales à point.
- Tabulations ou espaces comme séparateurs.
- Une première ligne non numérique est considérée comme en-tête.
- Les lignes vides et les commentaires commençant par `#` sont ignorés.
- Limite actuelle : 5 000 points par surface.

## Exemple

Le fichier `points-exemple.csv` illustre le format français `Numero;X;Y;Z`.

Pour le moment, `MNTIMPORT` reçoit le contenu du fichier dans `data`. Le branchement à une boîte de dialogue de sélection de fichier dans l'interface CADCraft est une étape d'intégration distincte.
