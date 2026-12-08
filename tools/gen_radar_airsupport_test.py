# Builds References/Radar_AirSupport_Test.Group and its language files from the
# developers' radar and fighter blocks in References/scramble.Mission.
# Usage: python tools/gen_radar_airsupport_test.py References
# Builds References/Radar_AirSupport_Test.Group (+ language sidecars).
import re, sys, os
REF = sys.argv[1]
src = open(os.path.join(REF, 'scramble.Mission'), encoding='utf-8', errors='replace').read()

def dev_block(idx):
    i = src.find(f'\n  Index = {idx};\n'); h = src.rfind('{', 0, i); hs = src.rfind('\n', 0, h - 2)
    k = h + 1; d = 1
    while d:
        d += (src[k] == '{') - (src[k] == '}'); k += 1
    return src[hs + 1:k]

class B:
    def __init__(s): s.next = 1; s.out = []; s.lc = {}; s.lcn = 1
    def id(s): v = s.next; s.next += 1; return v
    def text(s, t): n = s.lcn; s.lcn += 1; s.lc[n] = t; return n

b = B()
def L(xs): return '[' + ','.join(str(x) for x in xs) + ']'
def mcu(kind, idx, name, x, z, targets=(), objects=(), extra=(), y=0.0, children=''):
    lines = [kind, '{', f'  Index = {idx};', f'  Name = "{name}";', '  Desc = "";',
             f'  Targets = {L(targets)};', f'  Objects = {L(objects)};',
             f'  XPos = {x:.3f};', f'  YPos = {y:.3f};', f'  ZPos = {z:.3f};',
             '  XOri = 0;', '  YOri = 0;', '  ZOri = 0;']
    lines += [f'  {k} = {v};' for k, v in extra]
    if children: lines.append(children)
    lines.append('}')
    return '\n'.join(lines)

def subtitle(idx, name, x, z, lc, coal, rgb):
    info = ('  SubtitleInfo\n  {\n    Duration = 10;\n    FontSize = 24;\n    HAlign = 1;\n    VAlign = 1;\n'
            f'    RColor = {rgb[0]};\n    GColor = {rgb[1]};\n    BColor = {rgb[2]};\n    LCText = {lc};\n  }}\n  \n'
            f'  Coalitions = {coal};')
    return mcu('MCU_TR_Subtitle', idx, name, x, z, extra=[('Enabled', 1)], children=info)

def timer(idx, name, x, z, t, targets):
    return mcu('MCU_Timer', idx, name, x, z, targets, extra=[('Time', f'{t:g}'), ('Random', 100)])

def entity(idx, x, y, z, mis, enabled, targets=(), events=(), name='Vehicle entity'):
    ev = ''
    if events:
        ev = '  OnEvents\n  {\n' + ''.join(f'    OnEvent\n    {{\n      Type = {t};\n      TarId = {tar};\n    }}\n' for t, tar in events) + '  }'
    return mcu('MCU_TR_Entity', idx, name, x, z, targets, extra=[('Enabled', enabled), ('MisObjID', mis)], y=y, children=ev)

def object_block(tpl, idx, link, x, y, z, yori, name, overrides=()):
    t = tpl
    t = re.sub(r'(\n  Index = )\d+;', rf'\g<1>{idx};', t, 1)
    t = re.sub(r'(\n  LinkTrId = )\d+;', rf'\g<1>{link};', t, 1)
    t = re.sub(r'(\n  Name = ).*?;', rf'\1"{name}";', t, 1)
    for k, v in (('XPos', f'{x:.3f}'), ('YPos', f'{y:.3f}'), ('ZPos', f'{z:.3f}'), ('YOri', f'{yori:g}')) + tuple(overrides):
        t = re.sub(rf'(\n  {k} = ).*?;', rf'\g<1>{v};', t, 1)
    return t

def side(label, radar_tpl, radar_xyz, radar_yori, coal, rgb, plane_tpl, plane_country, plane_names, fighter_dx, fighter_yori, radius_m):
    rx, ry, rz = radar_xyz
    blocks = []
    # ids
    rv, re_ = b.id(), b.id()
    begin, t_init, d_busy0 = b.id(), b.id(), b.id()
    t_req, s_heard, t_route, t_check, a_cz, t_trig, cz, d_cz = (b.id() for _ in range(8))
    t_deny, t_deny2, s_denied, d_deny = (b.id() for _ in range(4))
    c_launch, d_route, a_busy, t_busy, s_busy, t_acc, s_acc = (b.id() for _ in range(7))
    t_go, a_planes, t_wp, wp, aa, t_end, s_leave, delete = (b.id() for _ in range(8))
    s_dead = b.id()
    p1, p1e, p2, p2e = b.id(), b.id(), b.id(), b.id()

    km = radius_m // 1000
    lc_heard = b.text(f'[TEST] {label}: air-support request received.')
    lc_acc = b.text(f'REQUEST ACCEPTED - 2 fighters dispatched to the {label} area.')
    lc_den = b.text(f'REQUEST DENIED - no friendly aircraft within {km} km of {label}.')
    lc_busy = b.text(f'{label}: fighters already dispatched. No further support this mission.')
    lc_leave = b.text(f'{label}: support flight is leaving the area.')
    lc_dead = b.text(f'{label} has been destroyed. Air support offline.')

    # radar
    blocks.append(object_block(radar_tpl, rv, re_, rx, ry, rz, radar_yori, label))
    blocks.append(entity(re_, rx, ry + 0.2, rz, rv, 1, events=[(85, t_req), (13, s_dead)]))
    # logic grid beside the radar (east of it)
    def P(col, row): return rx + 600 - row * 120, rz + 400 + col * 160
    blocks.append(mcu('MCU_TR_MissionBegin', begin, 'Translator Mission Begin', *P(0, 0), [t_init], extra=[('Enabled', 1)]))
    blocks.append(timer(t_init, 'Busy reply off at start', *P(1, 0), 1, [d_busy0]))
    blocks.append(mcu('MCU_Deactivate', d_busy0, 'Deactivate busy reply', *P(2, 0), [t_busy]))
    blocks.append(timer(t_req, 'RADAR: air support request (event 85)', *P(0, 1), 0, [s_heard, t_route, t_busy]))
    blocks.append(subtitle(s_heard, 'TEST: request received', *P(1, 1), lc_heard, coal, rgb))
    blocks.append(timer(t_route, 'Request gate', *P(0, 2), 0, [t_check]))
    blocks.append(timer(t_check, 'Check friendlies', *P(1, 2), 0, [a_cz, t_trig]))
    blocks.append(mcu('MCU_Activate', a_cz, 'Activate zone check', *P(2, 2), [cz]))
    blocks.append(timer(t_trig, 'Run zone check', *P(3, 2), 0.25, [cz, t_deny]))
    blocks.append(mcu('MCU_CheckZone', cz, f'Friendly plane within {km} km', *P(4, 2), [d_cz, c_launch, d_deny],
                      extra=[('Zone', radius_m), ('Cylinder', 1), ('Closer', 1), ('PlaneCoalitions', coal)]))
    blocks.append(mcu('MCU_Deactivate', d_cz, 'Deactivate zone check', *P(5, 2), [cz]))
    blocks.append(timer(t_deny, 'No answer after 12 s', *P(4, 3), 12, [d_cz, t_deny2]))
    blocks.append(timer(t_deny2, 'Deny', *P(5, 3), 3, [s_denied]))
    blocks.append(subtitle(s_denied, 'REQUEST DENIED', *P(6, 3), lc_den, coal, rgb))
    blocks.append(mcu('MCU_Deactivate', d_deny, 'Cancel deny', *P(5, 1), [t_deny]))
    blocks.append(mcu('MCU_Counter', c_launch, 'Launch once', *P(5, 4), [d_route, a_busy, t_go, t_acc], extra=[('Counter', 1), ('Dropcount', 0)]))
    blocks.append(mcu('MCU_Deactivate', d_route, 'Close request gate', *P(6, 4), [t_route]))
    blocks.append(mcu('MCU_Activate', a_busy, 'Busy reply on', *P(7, 4), [t_busy]))
    blocks.append(timer(t_busy, 'Busy reply', *P(1, 5), 3, [s_busy]))
    blocks.append(subtitle(s_busy, 'Already dispatched', *P(2, 5), lc_busy, coal, rgb))
    blocks.append(timer(t_acc, 'Accept', *P(6, 5), 3, [s_acc]))
    blocks.append(subtitle(s_acc, 'REQUEST ACCEPTED', *P(7, 5), lc_acc, coal, rgb))
    blocks.append(timer(t_go, 'Launch fighters', *P(5, 6), 0.25, [a_planes, t_wp, t_end]))
    blocks.append(mcu('MCU_Activate', a_planes, 'Activate fighters', *P(6, 6), objects=[p1e, p2e]))
    blocks.append(timer(t_wp, 'Fly to radar', *P(7, 6), 2, [wp]))
    blocks.append(mcu('MCU_Waypoint', wp, 'Support area', rx, rz, [aa], [p1e], y=4000,
                      extra=[('Area', 5000), ('Speed', 750), ('Priority', 1)]))
    blocks.append(mcu('MCU_CMD_AttackArea', aa, 'Defend radar area (air)', rx + 300, rz, objects=[p1e], y=4000,
                      extra=[('AttackGround', 0), ('AttackAir', 1), ('AttackGTargets', 0), ('AttackArea', 10000), ('Time', 600), ('Priority', 1)]))
    blocks.append(timer(t_end, 'Leave after 15 min', *P(8, 6), 900, [s_leave, delete]))
    blocks.append(subtitle(s_leave, 'Support leaving', *P(9, 6), lc_leave, coal, rgb))
    blocks.append(mcu('MCU_Delete', delete, 'Remove fighters', *P(9, 5), objects=[p1e, p2e]))
    blocks.append(subtitle(s_dead, 'Radar destroyed', *P(0, 4), lc_dead, coal, rgb))
    # fighters (air start, hidden until launched)
    fx, fy, fz = rx + fighter_dx, 4000.0, rz
    for n, (pid, pe, nm) in enumerate(((p1, p1e, plane_names[0]), (p2, p2e, plane_names[1]))):
        x = fx + (0 if n == 0 else -150 * (1 if fighter_dx < 0 else -1)); z = fz + (0 if n == 0 else 150)
        blocks.append(object_block(plane_tpl, pid, pe, x, fy, z, fighter_yori, nm,
                                   overrides=(('Country', plane_country), ('StartType', 0), ('Callnum', n + 1))))
        blocks.append(entity(pe, x, fy + 0.2, z, pid, 0, targets=([] if n == 0 else [p1e]), name='Plane entity'))
    return blocks

# Coalitions follow Options Countries: 501-503 -> 1 (east), 601 -> 2 (US).
US = side('US radar AN/TPS-1C', dev_block(16289), (105412.391, 381.018, 262212.594), 181.27, '[2]', (0, 120, 150),
          dev_block(19123), 601, ('Support Lead', 'Support Wing'), -20000, 0, 30000)
EA = side('DPRK radar P-20', dev_block(3078), (209844.531, 987.582, 326566.594), 0.95, '[1]', (190, 0, 0),
          dev_block(15525), 503, ('Support Lead', 'Support Wing'), 20000, 180, 30000)

def indent(text, n): return '\n'.join(('  ' * n + l) if l else l for l in text.split('\n'))
def group(idx, name, blocks, depth):
    body = '\n\n\n'.join(indent(x, depth + 1) for x in blocks)
    pad = '  ' * depth
    return f'{pad}Group\n{pad}{{\n{pad}  Index = {idx};\n{pad}  Name = "{name}";\n{pad}  Desc = "";\n{body}\n{pad}}}'
g_top, g_us, g_ea = b.id(), b.id(), b.id()
inner = [group(g_us, 'US radar AN-TPS-1C test', US, 0), group(g_ea, 'DPRK radar P-20 test', EA, 0)]
text = group(g_top, 'Radar_AirSupport_Test', inner, 0) + '\n'
out = os.path.join(REF, 'Radar_AirSupport_Test.Group')
open(out, 'w', encoding='utf-8', newline='\r\n').write(text)
loc = '﻿' + ''.join(f'{k}:{v}\r\n' for k, v in sorted(b.lc.items()))
for ext in ('eng', 'chs', 'fra', 'ger', 'rus', 'spa'):
    open(os.path.join(REF, f'Radar_AirSupport_Test.{ext}'), 'w', encoding='utf-16-le', newline='').write(loc)
print('wrote', out, 'ids up to', b.next - 1, 'texts', len(b.lc))
