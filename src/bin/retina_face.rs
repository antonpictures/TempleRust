//! Host-side zero-retention face retina for TempleRust (Rust port of
//! tools/retina_face.swift).
//!
//! Usage: retina_face <image-path>
//! Reads ONE image from memory/disk, detects the face with Apple Vision, prints
//! one JSON line with a 32-dim quantized INTEGER geometry descriptor, exits.
//! No frame is retained between invocations. Pixels never enter TempleOS/QEMU.
//!
//! Descriptor (32 x i16, -256..=256):
//!   [0..10)   five landmark points (leftEye, rightEye, nose, mouthL, mouthR) x,y
//!             normalized to face box, centered at 0, scaled to 256
//!   [10..14)  face box center x,y and width,height normalized to image
//!   [14..24)  ten pairwise landmark distances (normalized by box diagonal)
//!   [24..32)  eight ratios of those distances
//! This is a geometric face signature - presence/liveness/coarse identity,
//! NOT a forensic deep-face embedding.

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CGPoint, CGRect, CFURL};

use objc2_foundation::{NSArray, NSDictionary};
use objc2_image_io::CGImageSource;
use objc2_vision::{
    VNDetectFaceLandmarksRequest, VNDetectFaceRectanglesRequest, VNFaceLandmarks2D,
    VNFaceLandmarkRegion2D, VNFaceObservation, VNImageOption, VNImageRequestHandler, VNRequest,
    VNObservation,
};

fn emit(faces: i32, x: i32, y: i32, vec: &[i32]) {
    let v = vec.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    println!("{{\"faces\":{},\"x\":{},\"y\":{},\"vec\":[{}]}}", faces, x, y, v);
}

fn zeros() -> Vec<i32> {
    vec![0; 32]
}

fn clamp256(v: i32) -> i32 {
    v.clamp(-256, 256)
}

fn face_from(obs: &NSArray<VNFaceObservation>, i: usize) -> Option<Retained<VNFaceObservation>> {
    obs.iter().nth(i)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        emit(0, 0, 0, &zeros());
        return;
    }
    let path = &args[1];

    let Some(url) = CFURL::from_file_path(path) else {
        emit(0, 0, 0, &zeros());
        return;
    };
    let source = unsafe { CGImageSource::with_url(&url, None) };
    let Some(source) = source else {
        emit(0, 0, 0, &zeros());
        return;
    };
    let Some(img) = (unsafe { source.image_at_index(0, None) }) else {
        emit(0, 0, 0, &zeros());
        return;
    };

    unsafe {
        let rect_req = VNDetectFaceRectanglesRequest::new();
        let mark_req = VNDetectFaceLandmarksRequest::new();
        let options = NSDictionary::<VNImageOption, AnyObject>::new();
        let handler = VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            &img,
            &options,
        );
        let requests = NSArray::from_slice(&[
            rect_req.as_ref() as &VNRequest,
            mark_req.as_ref() as &VNRequest,
        ]);
        let _ = handler.performRequests_error(&requests);

        // Ignore tiny/partial detections (posters, hands, edge artifacts).
        let rect_results = rect_req.results().unwrap_or_default();
        let mut candidates: Vec<Retained<VNFaceObservation>> = Vec::new();
        for i in 0..rect_results.len() {
            if let Some(face) = face_from(&rect_results, i) {
                let bb = face.boundingBox();
                if bb.size.width >= 0.10 && bb.size.height >= 0.14 {
                    candidates.push(face);
                }
            }
        }
        let Some(face) = candidates.into_iter().next() else {
            emit(0, 0, 0, &zeros());
            return;
        };

        let bb: CGRect = face.boundingBox();
        let bw = bb.size.width.max(0.001);
        let bh = bb.size.height.max(0.001);

        let norm = |p: CGPoint| -> (i32, i32) {
            let nx = ((((p.x - bb.origin.x) / bw) * 2.0 - 1.0) * 256.0) as i32;
            let ny = ((((p.y - bb.origin.y) / bh) * 2.0 - 1.0) * 256.0) as i32;
            (clamp256(nx), clamp256(ny))
        };

        let first_point = |region: &VNFaceLandmarkRegion2D| -> Option<CGPoint> {
            if region.pointCount() == 0 {
                return None;
            }
            let ptr = region.normalizedPoints();
            if ptr.is_null() {
                None
            } else {
                Some(*ptr)
            }
        };

        let mut pts: Vec<(i32, i32)> = Vec::new();
        let mark_results = mark_req.results().unwrap_or_default();
        if let Some(face2) = face_from(&mark_results, 0) {
            if let Some(lm) = face2.landmarks() {
                let regions: [Option<Retained<VNFaceLandmarkRegion2D>>; 5] =
                    [lm.leftEye(), lm.rightEye(), lm.nose(), lm.outerLips(), lm.innerLips()];
                for region in regions.iter() {
                    match region.as_ref().map(|r| r.as_ref()).and_then(|r| first_point(r)) {
                        Some(p) => pts.push(norm(p)),
                        None => pts.push((0, 0)),
                    }
                }
            }
        }
        while pts.len() < 5 {
            pts.push((0, 0));
        }

        let mut vec: Vec<i32> = Vec::new();
        for p in &pts {
            vec.push(clamp256(p.0));
            vec.push(clamp256(p.1));
        }
        let mid_x = bb.origin.x + bb.size.width / 2.0;
        let mid_y = bb.origin.y + bb.size.height / 2.0;
        vec.push(clamp256(((mid_x - 0.5) * 512.0).round() as i32));
        vec.push(clamp256(((mid_y - 0.5) * 512.0).round() as i32));
        vec.push(clamp256((bw * 512.0).round() as i32));
        vec.push(clamp256((bh * 512.0).round() as i32));

        for i in 0..5 {
            for j in (i + 1)..5 {
                let dx = (pts[i].0 - pts[j].0) as f64;
                let dy = (pts[i].1 - pts[j].1) as f64;
                vec.push(clamp256(((dx * dx + dy * dy).sqrt() / 4.0).round() as i32));
            }
        }
        while vec.len() < 24 {
            vec.push(0);
        }
        let ds: Vec<i32> = vec[14..24].to_vec();
        for k in 0..8 {
            let a = ds[k] as f64;
            let b = std::cmp::max(1, ds[(k + 3) % 10].abs()) as f64;
            vec.push(clamp256(((a * 256.0) / b).round() as i32));
        }

        let cx = (mid_x * 160.0).round() as i32;
        let cy = ((1.0 - mid_y) * 120.0).round() as i32;
        emit(1, cx, cy, &vec[..32]);
    }
}
