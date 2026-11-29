import zipfile, pathlib, json, sys
z=zipfile.ZipFile(sys.argv[1])
root=pathlib.Path(__file__).parent / 'resources'
def put(n,obj):
 p=root/n;p.parent.mkdir(parents=True,exist_ok=True);p.write_text(json.dumps(obj,separators=(',',':'))+'\n',encoding='utf8')
def box(a,b,uv,rotation=None):
 d={'from':a,'to':b,'faces':{f:{'uv':uv,'texture':'#0'} for f in ['north','east','south','west','up','down']}}
 if rotation:d['rotation']=rotation
 return d
# An octagonal cage and copper windings based on the released OBJ bounds.
# Vanilla resource packs cannot parse the NeoForge OBJ loader.
prefix='assets/create_new_age/models/'
coil=json.loads(z.read(prefix+'block/generator_coil/block.json'))
for k in ('loader','flip_v','model'):coil.pop(k,None)
coil['credit']='Native cuboid approximation of the released Blockbench OBJ (Antarctic Gardens)'
elems=[box([6,0,6],[10,16,10],[0,0,2,8])]
for i in range(8):
 angle=i*45
 # Minecraft only permits small element rotations on older clients; use
 # equivalent north/east/south/west coordinates for quarter turns.
 r=angle%90
 for a,b,uv in [([3,2,-4],[13,14,-3],[2.5,0,5,3]),([5.5,3,-3],[10.5,13,0],[0,8,5,11]),([6.5,6.5,1],[9.5,9.5,6],[0,0,2,2])]:
  # diagonal sides at 45 degrees, quarter turns applied to coordinates.
  if r: a=[a[0],a[1],a[2]+3.5];b=[b[0],b[1],b[2]+3.5]
  for _ in range(i//2):a=[16-a[2],a[1],a[0]];b=[16-b[2],b[1],b[0]]
  lo=[min(x,y) for x,y in zip(a,b)];hi=[max(x,y) for x,y in zip(a,b)]
  elems.append(box(lo,hi,uv,{'origin':[8,8,8],'axis':'y','angle':45} if r else None))
coil['elements']=elems
put(prefix+'block/generator_coil/native.json',coil)
item=json.loads(z.read(prefix+'block/generator_coil/item.json'))
for k in ('loader','flip_v','model'):item.pop(k,None)
item['parent']='create_new_age:block/generator_coil/native'
put(prefix+'item/generator_coil_native.json',item)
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
