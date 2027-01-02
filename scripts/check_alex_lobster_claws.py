"""Independent post-draw qualification for a real client, not a packet/metadata substitute."""
import json,math,sys
from pathlib import Path
ACTIVE='000be174-0000-0006-0000-000200000001'
CONTROL='000be174-0000-0006-0000-000200000002'
def check(report):
    if report.get('status')!='PASS':raise ValueError('need a fully passing real-client report')
    seq=[];other=[]
    for step in report.get('steps',[]):
        r=step.get('result') or {};uid=r.get('entity')
        if uid not in (ACTIVE,CONTROL):continue
        if r.get('custom') is not True or r.get('visible') is not True or r.get('renderer')!='alexsmobs:lobster':raise ValueError('wrong renderer')
        stride=.6*math.cos(3*r['stride_phase']+2)*r['stride_amount']
        # Original rest angle and both stride offsets, independent of what the network reported.
        joints=[('arm_left',.6981-stride,45),('arm_right',-.6981-stride,-45),
                ('hand_left',.6981,-30),('hand_right',-.6981,30)]
        values=[(r['part_pose.'+name][4]-neutral)/math.radians(angle) for name,neutral,angle in joints]
        if not all(math.isfinite(v) and -.008<v<1.008 for v in values) or max(values)-min(values)>.012:
            raise ValueError(f'wrong differential joint rotations for {uid}: {values}')
        (seq if uid==ACTIVE else other).append(sum(values)/4)
    if not other or max(map(abs,other))>.008:raise ValueError('untreated Lobster moved its claws')
    if len(seq)<9 or abs(seq[0])>.008 or abs(seq[-1])>.008 or max(seq)<.85:raise ValueError(f'incomplete close and release: {seq}')
    peak=seq.index(max(seq))
    if not any(.1<v<.85 for v in seq[:peak]) or not any(.1<v<.85 for v in seq[peak+1:]):
        raise ValueError(f'no observed intermediate close/release: {seq}')
    return seq
if __name__=='__main__':print(check(json.loads(Path(sys.argv[1]).read_text())))
