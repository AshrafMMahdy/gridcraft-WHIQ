"""WHIQ (item 29.8.1): pivot-whatif.xlsx — pivot-slicer.xlsx with what-if changes in its PivotTable's Excel 2010 extension
(`x14:pivotChanges`), which GridCraft does not keep (it keeps the extension's attributes): the contract test of `open`'s
`would_drop` needs a loss it still names. Run from this folder: python3 make_pivot_whatif.py"""
import zipfile

SRC, OUT = "pivot-slicer.xlsx", "pivot-whatif.xlsx"
OLD = '<x14:pivotTableDefinition hideValuesRow="1" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"/>'
NEW = ('<x14:pivotTableDefinition hideValuesRow="1" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main">'
       '<x14:pivotChanges count="0"/></x14:pivotTableDefinition>')

with zipfile.ZipFile(SRC) as src, zipfile.ZipFile(OUT, "w", zipfile.ZIP_DEFLATED) as out:
    for info in src.infolist():
        data = src.read(info.filename)
        if info.filename == "xl/pivotTables/pivotTable1.xml":
            text = data.decode("utf-8")
            assert OLD in text, "the fixture's extension changed"
            data = text.replace(OLD, NEW).encode("utf-8")
        out.writestr(info, data)

# (item 29.8.4) the same workbook as an Excel template (.xltx): only its main part's content type differs.
with zipfile.ZipFile("pivot-whatif.xlsx") as src, zipfile.ZipFile("pivot-whatif.xltx", "w", zipfile.ZIP_DEFLATED) as out:
    for info in src.infolist():
        data = src.read(info.filename)
        if info.filename == "[Content_Types].xml":
            data = data.replace(b"spreadsheetml.sheet.main+xml", b"spreadsheetml.template.main+xml")
        out.writestr(info, data)
