# Open Food Facts data

Contains data from [Open Food Facts](https://world.openfoodfacts.org/data), available under the [Open Database License (ODbL) 1.0](https://opendatacommons.org/licenses/odbl/1-0/).

MacroMCP retrieves product names, barcodes, country tags and nutritional information from Open Food Facts and caches them in SQLite. The repository also distributes a machine-readable extract of the Open Food Facts country taxonomy under ODbL 1.0. The extract selects the two-letter country code and canonical tag and sorts the rows by code. [Download the extract](src/countries.tsv) · [Upstream taxonomy](https://static.openfoodfacts.org/data/taxonomies/countries.json)

## Publishing catalogue data or outputs

- Display the credit above alongside public results, charts or other works produced from the catalogue. Link both the source and the license. For a plain-text export, include both URLs.
- When redistributing the database or a derivative database, keep existing copyright, database-right and license notices and include the license or its URL.
- If you publicly use a derivative database, including through a work produced from it, offer recipients the machine-readable derivative database or the qualifying alterations described in section 4.6. Use the share-alike terms in section 4.4.
- If a distributed copy has technical restrictions, also make an unrestricted copy available as required by section 4.7.

Use the relevant catalogue extract or changeset for that offer. A running MacroMCP SQLite file can also contain private diary entries, notes and agent credentials. The [full license](https://opendatacommons.org/licenses/odbl/1-0/) sets out the conditions.
