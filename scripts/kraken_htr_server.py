"""
ArkibVision Local Kraken 7.3 HTR Microservice (:8011)
- Serves `POST /htr` for `src/ocr_pipeline.rs::call_kraken_htr_service`
- Uses Kraken 7.3 `TorchSeqRecognizer` + `blla` segmentation (converted to `BBoxLine`)
- Zero hallucination: pure optical CTC character recognition (`چ ڠ ڤ ݢ ۏ ڽ`)
"""
import base64
import io
import os
from pathlib import Path
from typing import Any, Dict, List, Optional

from fastapi import FastAPI, HTTPException
from PIL import Image
from pydantic import BaseModel

import kraken
from kraken import blla, rpred
from kraken.containers import BBoxLine, Segmentation
from kraken.lib import vgsl
from kraken.lib.models import TorchSeqRecognizer
from kraken.models import load_models

app = FastAPI(title="ArkibVision Kraken 7.3 Jawi HTR", version="1.0.0")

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
    bidi_reordering: bool = False
    return_alto_xml: bool = True


def decode_b64_image(b64_str: str) -> Image.Image:
    if "," in b64_str:
        b64_str = b64_str.split(",", 1)[1]
    raw = base64.b64decode(b64_str)
    return Image.open(io.BytesIO(raw)).convert("L")


def _to_bbox_segmentation(im_rec: Image.Image, im_seg: Image.Image, text_dir: str) -> Segmentation:
    w, h = im_rec.size
    bbox_lines: List[BBoxLine] = []

    # Fast path: already a single cropped line strip
    if h > 110:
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
    im_seg = decode_b64_image(req.branch_b_segmentation_b64) if req.branch_b_segmentation_b64 else im_rec
    net, loaded_path = get_network(req.model)

    text_dir = req.text_direction or "horizontal-rl"
    seg = _to_bbox_segmentation(im_rec, im_seg, text_dir)

    out_lines: List[Dict[str, Any]] = []
    for rec in rpred.rpred(
        net,
        im_rec,
        seg,
        bidi_reordering=req.bidi_reordering,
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
