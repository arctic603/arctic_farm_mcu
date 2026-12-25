"""A* 2-layer router for the Arctic603 board (KiCad 10 pcbnew)."""
import sys, math, heapq, json
import numpy as np
sys.path.insert(0, r'F:\Kicad\bin\Lib\site-packages')
import pcbnew

RES = 0.05         # mm per cell
X0, Y0 = -0.5, -0.5
X1, Y1 = 105.5, 45.5
NX = int(round((X1 - X0) / RES)) + 1
NY = int(round((Y1 - Y0) / RES)) + 1

F, B = 0, 1
INF = float('inf')


def _mark(arr, x1, y1, x2, y2, code, m):
    i0 = max(0, int(round((min(x1, x2) - X0 - m) / RES)))
    i1 = min(NX - 1, int(round((max(x1, x2) - X0 + m) / RES)))
    j0 = max(0, int(round((min(y1, y2) - Y0 - m) / RES)))
    j1 = min(NY - 1, int(round((max(y1, y2) - Y0 + m) / RES)))
    if i0 > i1 or j0 > j1:
        return
    sub = arr[j0:j1 + 1, i0:i1 + 1]
    if code == 0:
        sub[sub == 0] = -1
    else:
        sub[:] = code


def build_grids(board, margin=0.25, exclude_netcode=None):
    """Return (netF, netB) int32 arrays. 0 = free, -1 = no-net obstacle, >0 = netcode."""
    netF = np.zeros((NY, NX), dtype=np.int32)
    netB = np.zeros((NY, NX), dtype=np.int32)

    def skip(code):
        return exclude_netcode is not None and code == exclude_netcode

    def xform(px, py, ang):
        a = math.radians(ang)
        return px * math.cos(a) + py * math.sin(a), -px * math.sin(a) + py * math.cos(a)

    um = lambda v: v / 1e6

    for fp in board.GetFootprints():
        for p in fp.Pads():
            bb = p.GetBoundingBox()
            x1, y1 = um(bb.GetX()), um(bb.GetY())
            x2, y2 = um(bb.GetRight()), um(bb.GetBottom())
            code = p.GetNetCode()
            if code == 0:
                code = -1
            if skip(code):
                continue
            if p.IsOnLayer(pcbnew.F_Cu):
                _mark(netF, x1, y1, x2, y2, code, margin)
            if p.IsOnLayer(pcbnew.B_Cu):
                _mark(netB, x1, y1, x2, y2, code, margin)

    for t in board.GetTracks():
        if isinstance(t, pcbnew.PCB_VIA):
            p = t.GetPosition()
            x, y = um(p.x), um(p.y)
            r = um(t.GetWidth(pcbnew.F_Cu)) / 2.0
            code = t.GetNetCode() or -1
            if skip(code):
                continue
            _mark(netF, x - r, y - r, x + r, y + r, code, margin)
            _mark(netB, x - r, y - r, x + r, y + r, code, margin)
        else:
            s, e = t.GetStart(), t.GetEnd()
            x1, y1, x2, y2 = um(s.x), um(s.y), um(e.x), um(e.y)
            r = um(t.GetWidth()) / 2.0
            code = t.GetNetCode() or -1
            if skip(code):
                continue
            n = max(2, int(math.hypot(x2 - x1, y2 - y1) / (RES / 2)) + 1)
            arr = netF if t.GetLayer() == pcbnew.F_Cu else netB
            for k in range(n + 1):
                f = k / n
                cx = x1 + (x2 - x1) * f
                cy = y1 + (y2 - y1) * f
                _mark(arr, cx - r, cy - r, cx + r, cy + r, code, margin)

    for z in board.Zones():
        if z.GetIsRuleArea():
            bb = z.GetBoundingBox()
            _mark(netF, um(bb.GetX()), um(bb.GetY()), um(bb.GetRight()), um(bb.GetBottom()), -1, margin)
            _mark(netB, um(bb.GetX()), um(bb.GetY()), um(bb.GetRight()), um(bb.GetBottom()), -1, margin)

    for arr in (netF, netB):
        _mark(arr, X0, Y0, X1, Y0 + 0.5, -1, 0)
        _mark(arr, X0, Y1 - 0.5, X1, Y1, -1, 0)
        _mark(arr, X0, Y0, X0 + 0.5, Y1, -1, 0)
        _mark(arr, X1 - 0.5, Y0, X1, Y1, -1, 0)
    return netF, netB


def build_courtyard(board, margin=0.20):
    cyF = np.zeros((NY, NX), dtype=bool)
    cyB = np.zeros((NY, NX), dtype=bool)
    um = lambda v: v / 1e6

    def mark(arr, x1, y1, x2, y2, m):
        i0 = max(0, int(round((min(x1, x2) - X0 - m) / RES)))
        i1 = min(NX - 1, int(round((max(x1, x2) - X0 + m) / RES)))
        j0 = max(0, int(round((min(y1, y2) - Y0 - m) / RES)))
        j1 = min(NY - 1, int(round((max(y1, y2) - Y0 + m) / RES)))
        if i0 <= i1 and j0 <= j1:
            arr[j0:j1 + 1, i0:i1 + 1] = True

    for fp in board.GetFootprints():
        bb = fp.GetBoundingBox(False, False)
        x1, y1 = um(bb.GetX()), um(bb.GetY())
        x2, y2 = um(bb.GetRight()), um(bb.GetBottom())
        if fp.GetLayer() == pcbnew.B_Cu:
            mark(cyB, x1, y1, x2, y2, margin)
        else:
            mark(cyF, x1, y1, x2, y2, margin)
    return cyF, cyB


def cell(x, y):
    return int(round((y - Y0) / RES)), int(round((x - X0) / RES))


def xy(j, i):
    return X0 + i * RES, Y0 + j * RES


NB8 = [(-1, -1, 1.4142), (-1, 0, 1.0), (-1, 1, 1.4142),
       (0, -1, 1.0), (0, 1, 1.0),
       (1, -1, 1.4142), (1, 0, 1.0), (1, 1, 1.4142)]


def dilate(mask, r):
    out = mask.copy()
    for d in range(1, r + 1):
        out[d:, :] |= mask[:-d, :]
        out[:-d, :] |= mask[d:, :]
        out[:, d:] |= mask[:, :-d]
        out[:, :-d] |= mask[:, d:]
    return out


def via_mask(netF, netB, netcode, radius_mm=0.5):
    """Cells where a via of given radius fits on both layers."""
    bf = ~((netF == 0) | (netF == netcode))
    bb = ~((netB == 0) | (netB == netcode))
    r = int(round(radius_mm / RES))
    return ~dilate(bf | bb, r)


def astar(netF, netB, netcode, start, goal, via_cost=30.0, viaOK=None, start_layers=(F, B), goal_layer=None):
    sj, si = cell(*start)
    gj, gi = cell(*goal)
    grids = (netF, netB)

    def free(arr, j, i):
        v = arr[j, i]
        return v == 0 or v == netcode

    if not free(netF, sj, si) and not free(netB, sj, si):
        return None

    g = [np.full((NY, NX), INF, dtype=np.float32) for _ in range(2)]
    par = [np.full((NY, NX), -1, dtype=np.int64) for _ in range(2)]
    pq = []
    for pcbL in start_layers:
        Li = 0 if pcbL == F else 1
        if free(grids[Li], sj, si):
            g[Li][sj, si] = 0.0
            heapq.heappush(pq, (math.hypot(sj - gj, si - gi), 0.0, Li, sj, si))

    goal_reached = None
    while pq:
        f, gc, L, j, i = heapq.heappop(pq)
        if gc > g[L][j, i]:
            continue
        if j == gj and i == gi and (goal_layer is None or L == goal_layer):
            goal_reached = (L, j, i)
            break
        arr = grids[L]
        for dj, di, c in NB8:
            nj, ni = j + dj, i + di
            if nj < 0 or ni < 0 or nj >= NY or ni >= NX:
                continue
            if not free(arr, nj, ni):
                continue
            if dj != 0 and di != 0:
                if not free(arr, j + dj, i) or not free(arr, j, i + di):
                    continue
            ng = gc + c
            if ng < g[L][nj, ni]:
                g[L][nj, ni] = ng
                par[L][nj, ni] = (L * NY + j) * NX + i
                heapq.heappush(pq, (ng + math.hypot(nj - gj, ni - gi), ng, L, nj, ni))
        if viaOK is not None and viaOK[j, i]:
            L2 = 1 - L
            ng = gc + via_cost
            if ng < g[L2][j, i]:
                g[L2][j, i] = ng
                par[L2][j, i] = (L * NY + j) * NX + i
                heapq.heappush(pq, (ng + math.hypot(j - gj, i - gi), ng, L2, j, i))

    if goal_reached is None:
        return None
    L, j, i = goal_reached
    pts = []
    while True:
        pts.append((F if L == 0 else B, *xy(j, i)))
        p = par[L][j, i]
        if p < 0:
            break
        Lp = int(p // (NY * NX))
        rem = int(p % (NY * NX))
        j, i = rem // NX, rem % NX
        L = Lp
    pts.reverse()
    return pts


def simplify(pts, tol=0.02):
    if not pts:
        return pts
    out = [pts[0]]
    for p in pts[1:]:
        if p[0] != out[-1][0]:
            out.append(p)
            continue
        if len(out) >= 2 and out[-2][0] == p[0]:
            (l0, x0, y0), (l1, x1, y1) = out[-2], out[-1]
            cross = (x1 - x0) * (p[2] - y0) - (y1 - y0) * (p[1] - x0)
            if abs(cross) < tol:
                out[-1] = p
                continue
        out.append(p)
    return out


def free_spots(netF, netB, w, h, step=0.25, layer='both', cyF=None, cyB=None):
    res = []
    for y in np.arange(0.5, 44.5, step):
        for x in np.arange(0.5, 104.5, step):
            j0, i0 = cell(x - w / 2, y - h / 2)
            j1, i1 = cell(x + w / 2, y + h / 2)
            if j0 < 0 or i0 < 0 or j1 >= NY or i1 >= NX:
                continue
            ok = True
            if layer in ('both', 'F'):
                if not (netF[j0:j1 + 1, i0:i1 + 1] == 0).all():
                    ok = False
                elif cyF is not None and cyF[j0:j1 + 1, i0:i1 + 1].any():
                    ok = False
            if ok and layer in ('both', 'B'):
                if not (netB[j0:j1 + 1, i0:i1 + 1] == 0).all():
                    ok = False
                elif cyB is not None and cyB[j0:j1 + 1, i0:i1 + 1].any():
                    ok = False
            if ok:
                res.append((x, y))
    return res