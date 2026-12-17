"""
ArkibVision Local Kraken 7.3 HTR Microservice (:8011)
- Serves `POST /htr` for `src/ocr_pipeline.rs` & `src/direct_chat.rs`
- Uses fast horizontal ink-projection line splitting + `blla` fallback
- Uses Kraken 7.3 `TorchSeqRecognizer` with `bidi_reordering='R'` for RTL Jawi (`چ ڠ ڤ ݢ ۏ ڽ`)
- Zero hallucination: pure optical CTC character recognition (~0.3s on CPU)
"""
import base64
import io
import os
from pathlib import Path
from typing import Any, Dict, List, Optional

import numpy as np
from fastapi import FastAPI, HTTPException
from PIL import Image
from pydantic import BaseModel

from kraken import blla, rpred
from kraken.containers import BBoxLine, Segmentation
from kraken.lib import vgsl
from kraken.lib.models import TorchSeqRecognizer
from kraken.models import load_models

app = FastAPI(title="ArkibVision Kraken 7.3 Jawi HTR", version="1.1.0")

REPO_MODELS = Path(__file__).resolve().parent.parent / "models"
DEFAULT_MODEL = str(REPO_MODELS / "jawi_arkib_best.safetensors")
MODEL_PATH = os.environ.get("KRAKEN_MODEL_PATH", DEFAULT_MODEL)
_NET_CACHE: Dict[str, Any] = {}


def get_network(requested_model: Optional[str] = None):
    path = MODEL_PATH
    if requested_model:
        for base in [REPO_MODELS, Path("/models")]:
            cand = base / Path(requested_model).name
            if cand.is_file():
                path = str(cand)
                break
        else:
            if Path(requested_model).is_file():
                path = requested_model

    if path not in _NET_CACHE:
        p = Path(path)
        if not p.is_file():
            raise FileNotFoundError(f"Kraken model not found: {path}")
        if path.endswith(".safetensors"):
            models = load_models(p, tasks=["recognition"])
            if not models:
                raise RuntimeError(f"No recognition model found in {path}")
            _NET_CACHE[path] = TorchSeqRecognizer(models[0])
        else:
            _NET_CACHE[path] = TorchSeqRecognizer(vgsl.TorchVGSLModel.load_model(path))
    return _NET_CACHE[path], path


class HtrRequest(BaseModel):
    image_base64: Optional[str] = None
    branch_a_recognition_b64: Optional[str] = None
    branch_b_segmentation_b64: Optional[str] = None
    model: Optional[str] = None
    text_direction: str = "horizontal-rl"
    bidi_reordering: Optional[Any] = None
    return_alto_xml: bool = True


def decode_b64_image(b64_str: str) -> Image.Image:
    if "," in b64_str:
        b64_str = b64_str.split(",", 1)[1]
    raw = base64.b64decode(b64_str)
    return Image.open(io.BytesIO(raw)).convert("L")


def _horizontal_projection_lines(im: Image.Image) -> List[BBoxLine]:
    """Fast (~5ms) horizontal ink-projection splitter for clean & framed multi-line Jawi pages/posters."""
    arr = np.array(im)
    h, w = arr.shape
    # Adaptive dark-ink threshold (ignores light paper & blue notebook rules)
    p20 = float(np.percentile(arr, 15))
    p85 = float(np.percentile(arr, 85))
    thresh = min(155.0, p20 + (p85 - p20) * 0.45)
    dark = arr < thresh

    # Auto-trim decorative outer borders (e.g. framed posters / illuminated manuscripts):
    # Skip left/right edge strips (up to 14% width) if they contain vertical border columns (>55% dark rows),
    # and skip top/bottom horizontal border rows (>55% dark cols).
    x0_trim, x1_trim = 0, w
    max_x_margin = int(w * 0.14)
    col_density = dark.mean(axis=0)
    if max_x_margin > 8:
        left_borders = np.where(col_density[:max_x_margin] > 0.50)[0]
        if len(left_borders) > 0:
            x0_trim = min(max_x_margin, int(left_borders[-1]) + 6)
        right_borders = np.where(col_density[w - max_x_margin :] > 0.50)[0]
        if len(right_borders) > 0:
            x1_trim = max(w - max_x_margin, (w - max_x_margin) + int(right_borders[0]) - 6)

    y0_trim, y1_trim = 0, h
    max_y_margin = int(h * 0.10)
    inner_dark = dark[:, x0_trim:x1_trim]
    inner_w = max(1, x1_trim - x0_trim)
    row_density = inner_dark.mean(axis=1)
    if max_y_margin > 8:
        top_borders = np.where(row_density[:max_y_margin] > 0.50)[0]
        if len(top_borders) > 0:
            y0_trim = min(max_y_margin, int(top_borders[-1]) + 6)
        bot_borders = np.where(row_density[h - max_y_margin :] > 0.50)[0]
        if len(bot_borders) > 0:
            y1_trim = max(h - max_y_margin, (h - max_y_margin) + int(bot_borders[0]) - 6)

    ink = inner_dark.sum(axis=1)
    min_px = max(3, int(inner_w * 0.012))

    raw_bands = []
    in_band = False
    start = y0_trim
    for y in range(y0_trim, y1_trim):
        if ink[y] >= min_px and not in_band:
            in_band = True
            start = y
        elif ink[y] < min_px and in_band:
            in_band = False
            if y - start >= 12:
                raw_bands.append((start, y))
    if in_band and y1_trim - start >= 12:
        raw_bands.append((start, y1_trim))

    # Filter out thin horizontal ornamental divider bars (much thinner than median text line height)
    if len(raw_bands) >= 3:
        heights = sorted(y1 - y0 for y0, y1 in raw_bands)
        med_h = heights[len(heights) // 2]
        raw_bands = [(y0, y1) for y0, y1 in raw_bands if (y1 - y0) >= max(12, int(med_h * 0.35))]

    # Multi-column newspaper fallback: if a tall band (>=110px on wide pages) didn't split
    # horizontally (e.g. a photo on the left blocking gaps beside a right-side Jawi article),
    # try splitting the right half (RTL primary column) independently.
    final_boxes: List[tuple] = []
    for y0, y1 in raw_bands:
        band_h = y1 - y0
        if band_h >= 110 and inner_w >= 450:
            rx0 = x0_trim + int(inner_w * 0.52)
            r_dark = dark[y0:y1, rx0:x1_trim]
            r_w = max(1, x1_trim - rx0)
            r_ink = r_dark.sum(axis=1)
            r_min = max(3, int(r_w * 0.02))
            sub_bands = []
            s_in = False
            s_start = 0
            for sy in range(band_h):
                if r_ink[sy] >= r_min and not s_in:
                    s_in = True
                    s_start = sy
                elif r_ink[sy] < r_min and s_in:
                    s_in = False
                    if sy - s_start >= 10:
                        sub_bands.append((y0 + s_start, y0 + sy))
            if s_in and band_h - s_start >= 10:
                sub_bands.append((y0 + s_start, y1))
            if len(sub_bands) >= 2:
                for sy0, sy1 in sub_bands:
                    final_boxes.append((rx0, max(y0_trim, sy0 - 6), x1_trim, min(y1_trim, sy1 + 6)))
                continue
        final_boxes.append((x0_trim, max(y0_trim, y0 - 10), x1_trim, min(y1_trim, y1 + 10)))

    return [BBoxLine(id=f"line_{i}", bbox=box) for i, box in enumerate(final_boxes)]


def _to_bbox_segmentation(im_rec: Image.Image, im_seg: Image.Image, text_dir: str) -> Segmentation:
    w, h = im_rec.size
    bbox_lines: List[BBoxLine] = []

    if h > 96:
        # 1. Fast horizontal ink-projection splitter first (~5ms)
        proj_lines = _horizontal_projection_lines(im_rec)
        if len(proj_lines) >= 2:
            bbox_lines = proj_lines
        elif h >= 600:
            # 2. Full-page manuscript scans: fall back to Kraken neural `blla`
            try:
                seg = blla.segment(im_seg, text_direction=text_dir)
                for idx, ln in enumerate(getattr(seg, "lines", []) or []):
                    pts = getattr(ln, "boundary", None) or getattr(ln, "baseline", None) or []
                    if not pts:
                        continue
                    xs = [int(pt[0]) for pt in pts]
                    ys = [int(pt[1]) for pt in pts]
                    x0 = max(0, min(xs) - 4)
                    y0 = max(0, min(ys) - 8)
                    x1 = min(w, max(xs) + 4)
                    y1 = min(h, max(ys) + 8)
                    if x1 - x0 >= 8 and y1 - y0 >= 8:
                        bbox_lines.append(BBoxLine(id=f"line_{idx}", bbox=(x0, y0, x1, y1)))
            except Exception:
                bbox_lines = []
        elif len(proj_lines) == 1:
            bbox_lines = proj_lines

    if not bbox_lines:
        bbox_lines = [BBoxLine(id="line_0", bbox=(0, 0, w, h))]

    return Segmentation(
        type="bbox",
        imagename="page.png",
        text_direction=text_dir,
        script_detection=False,
        lines=bbox_lines,
        regions={},
        line_orders=[],
    )


@app.get("/health")
def health():
    try:
        _, loaded_path = get_network(None)
        return {
            "status": "ok",
            "kraken_version": "7.3",
            "model": loaded_path,
        }
    except Exception as e:
        return {"status": "degraded", "error": str(e)}


@app.post("/htr")
def run_htr(req: HtrRequest):
    b64_rec = req.branch_a_recognition_b64 or req.image_base64
    if not b64_rec:
        raise HTTPException(status_code=400, detail="Missing image_base64")

    im_rec = decode_b64_image(b64_rec)
    # Upscale small low-res images 2x so each Jawi line strip is ~64px tall for crisp titik
    if im_rec.height < 420 and im_rec.height > 96:
        im_rec = im_rec.resize((im_rec.width * 2, im_rec.height * 2), Image.BICUBIC)
    im_seg = decode_b64_image(req.branch_b_segmentation_b64) if req.branch_b_segmentation_b64 else im_rec
    if im_seg.size != im_rec.size:
        im_seg = im_seg.resize(im_rec.size, Image.BICUBIC)

    net, loaded_path = get_network(req.model)
    text_dir = req.text_direction or "horizontal-rl"
    seg = _to_bbox_segmentation(im_rec, im_seg, text_dir)

    # Kraken 7 models trained with --reorder & --base-dir R need bidi_reordering='R'
    # to convert visual LTR CTC output back into logical RTL Jawi (preserving Hijri digits).
    bidi_arg = "R" if text_dir == "horizontal-rl" else False

    out_lines: List[Dict[str, Any]] = []
    for rec in rpred.rpred(
        net,
        im_rec,
        seg,
        bidi_reordering=bidi_arg,
    ):
        txt = (rec.prediction or "").strip()
        confs = list(rec.confidences) if getattr(rec, "confidences", None) else []
        avg_conf = float(sum(confs) / len(confs)) if confs else 0.85
        bbox = getattr(rec, "bbox", None)
        poly = [[bbox[0], bbox[1]], [bbox[2], bbox[1]], [bbox[2], bbox[3]], [bbox[0], bbox[3]]] if bbox else None
        if txt:
            out_lines.append({
                "text": txt,
                "confidence": round(avg_conf, 4),
                "polygon": poly,
            })

    joined = "\n".join(l["text"] for l in out_lines)
    return {
        "engine": "kraken-7.3",
        "model": Path(loaded_path).name,
        "lines": out_lines,
        "text": joined,
        "alto_xml": None,
    }
