import zipfile, pathlib, json, sys
from generate_coil_model import coil_elements
z=zipfile.ZipFile(sys.argv[1])
root=pathlib.Path(__file__).parent / 'resources'
def put(n,obj):
 p=root/n;p.parent.mkdir(parents=True,exist_ok=True);p.write_text(json.dumps(obj,separators=(',',':'))+'\n',encoding='utf8')
def box(a,b,uv,rotation=None):
 d={'from':a,'to':b,'faces':{f:{'uv':uv,'texture':'#0'} for f in ['north','east','south','west','up','down']}}
 if rotation:d['rotation']=rotation
 return d
# Vanilla resource packs cannot parse the NeoForge OBJ loader. Preserve the
# released cuboids and rectangular faces; approximate only tapered tube quads.
prefix='assets/create_new_age/models/'
coil=json.loads(z.read(prefix+'block/generator_coil/block.json'))
for k in ('loader','flip_v','model'):coil.pop(k,None)
coil['credit']='Native conversion of the released Blockbench OBJ (Antarctic Gardens); tapered tube approximated'
coil['elements']=coil_elements(z.read(prefix+'block/generator_coil/generator_coil.obj').decode())
put(prefix+'block/generator_coil/native.json',coil)
item=json.loads(z.read(prefix+'block/generator_coil/item.json'))
for k in ('loader','flip_v','model'):item.pop(k,None)
item['parent']='create_new_age:block/generator_coil/native'
put(prefix+'item/generator_coil_native.json',item)
if '--coil-only' in sys.argv[2:]:
 sys.exit(0)
brush=json.loads(z.read(prefix+'block/carbon_brushes/coil.json'))
brush['elements'].append(box([6,0,6],[10,16,10],[8,0,10,8]))
brush.pop('groups',None)
put(prefix+'block/carbon_brushes/native_rotor.json',brush)
for name in ['generator_coil','carbon_brushes']:
 for path in ['recipe/shaped','loot_table/blocks']:
  n=f'data/create_new_age/{path}/{name}.json'; p=root/n;p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(z.read(n))
for n in ['data/minecraft/tags/block/mineable/pickaxe.json','data/minecraft/tags/block/needs_stone_tool.json','data/minecraft/tags/block/needs_iron_tool.json']:
 if n in z.namelist():
  vals=json.loads(z.read(n))['values'];p=root/n
  if p.exists(): obj=json.loads(p.read_text())
  else: obj={'replace':False,'values':[]}
  obj['values']+= [x for x in vals if x in ['create_new_age:generator_coil','create_new_age:carbon_brushes'] and x not in obj['values']]
  if any(x in vals for x in ['create_new_age:generator_coil','create_new_age:carbon_brushes']): put(n,obj)
