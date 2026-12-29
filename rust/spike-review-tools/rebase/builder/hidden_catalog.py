"""A catalog whose tables are named like types, functions and bound names; `hidden.json` is its export for Rust."""
import sys, json
sys.path.insert(0, '/home/user/nql/python')
from nql.catalog import SchemaCatalog
from nql.types.cardinality import Alignment, CatalogEntry
from nql.types.element import BOOL, FieldDef, ListType, StructType
from nql.types.type import NqlType
from nql.types import default_catalog as D

def build():
    INT, TEXT, FLOAT = D.INT, D.TEXT, D.FLOAT
    s = lambda k, o=False: NqlType(k, optional=o)
    st = lambda **f: StructType(fields=tuple(FieldDef(n, t) for n, t in f.items()))
    def lst(item, name, o=False): return NqlType(ListType(Alignment(CatalogEntry(name)), item), optional=o)
    c = SchemaCatalog()
    c.register('int', lst(s(st(list=s(INT), text=s(TEXT, True), value=s(INT), key=s(INT), bool=s(BOOL), int=s(INT))), 'int'),
               [{'list': 1, 'text': None, 'value': 2, 'key': 3, 'bool': True, 'int': 4}, {'list': 5, 'text': 'a', 'value': 6, 'key': 7, 'bool': False, 'int': 8}])
    c.register('list', s(INT, True), None)
    c.register('type', s(st(int=s(INT), float=s(FLOAT, True))), {'int': 1, 'float': None})
    c.register('bool', s(TEXT), 'yes')
    c.register('float', lst(s(FLOAT, True), 'float', True), [1.5, None])
    c.register('count', lst(s(INT), 'count'), [1, 2])
    c.register('group', lst(s(st(by=s(INT), into=s(INT), input=s(INT))), 'group'), [{'by': 1, 'into': 2, 'input': 3}])
    c.register('has_value', s(BOOL, True), None)
    c.register('x', lst(s(st(x=s(INT), y=lst(s(st(x=s(INT, True), z=s(INT))), 'x.y'))), 'x'), [{'x': 1, 'y': [{'x': None, 'z': 2}]}, {'x': 3, 'y': []}])
    return c

if __name__ == '__main__':
    from tools.export_corpus import catalog_json
    json.dump({'hidden': catalog_json(build())}, open('/tmp/claude-0/s/013218108222/scratchpad/r4review/hidden.json', 'w'))
