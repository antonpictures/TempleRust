// retina_face.swift — host-side zero-retention face retina for TempleRust.
//
// Usage: retina_face <image-path>
// Reads ONE image from memory/disk, detects the face with Apple Vision, prints
// one JSON line with a 32-dim quantized INTEGER geometry descriptor, exits.
// No frame is retained between invocations. Pixels never enter TempleOS/QEMU.
//
// Build: swiftc -O tools/retina_face.swift -o target/debug/retina_face
//
// Descriptor (32 x i16, -256..=256):
//   [0..10)   five landmark points (leftEye, rightEye, nose, mouthL, mouthR) x,y
//             normalized to face box, centered at 0, scaled to 256
//   [10..14)  face box center x,y and width,height normalized to image
//   [14..24)  ten pairwise landmark distances (normalized by box diagonal)
//   [24..32)  eight ratios of those distances
// This is a geometric face signature — presence/liveness/coarse identity,
// NOT a forensic deep-face embedding.

import Foundation
import CoreGraphics
import ImageIO
import Vision

func emit(_ faces: Int, _ x: Int, _ y: Int, _ vec: [Int]) {
    let v = vec.map(String.init).joined(separator: ",")
    print("{\"faces\":\(faces),\"x\":\(x),\"y\":\(y),\"vec\":[\(v)]}")
}

guard CommandLine.arguments.count >= 2 else {
    emit(0, 0, 0, [Int](repeating: 0, count: 32))
    exit(0)
}

let path = CommandLine.arguments[1]
guard let src = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
      let img = CGImageSourceCreateImageAtIndex(src, 0, nil) else {
    emit(0, 0, 0, [Int](repeating: 0, count: 32))
    exit(0)
}

let rectReq = VNDetectFaceRectanglesRequest()
let markReq = VNDetectFaceLandmarksRequest()
let handler = VNImageRequestHandler(cgImage: img, options: [:])
try? handler.perform([rectReq, markReq])

// Ignore tiny/partial detections (posters, hands, edge artifacts). A real
// face at this camera distance occupies a meaningful part of the frame.
let candidates = (rectReq.results ?? []).filter { r in
    r.boundingBox.width >= 0.10 && r.boundingBox.height >= 0.14
}
guard let face = candidates.first else {
    emit(0, 0, 0, [Int](repeating: 0, count: 32))
    exit(0)
}

let bb = face.boundingBox
let bw = max(bb.width, 0.001)
let bh = max(bb.height, 0.001)

func norm(_ p: CGPoint) -> (Int, Int) {
    let nx = Int((((p.x - bb.minX) / bw) * 2 - 1) * 256)
    let ny = Int((((p.y - bb.minY) / bh) * 2 - 1) * 256)
    return (max(-256, min(256, nx)), max(-256, min(256, ny)))
}

func firstPoint(_ region: VNFaceLandmarkRegion2D?) -> CGPoint? {
    guard let r = region, let p = r.normalizedPoints.first else { return nil }
    return p
}

var pts: [(Int, Int)] = []
if let lm = markReq.results?.first?.landmarks {
    let regions = [lm.leftEye, lm.rightEye, lm.nose, lm.outerLips, lm.innerLips]
    for region in regions {
        if let p = firstPoint(region) { pts.append(norm(p)) }
        else { pts.append((0, 0)) }
    }
}
while pts.count < 5 { pts.append((0, 0)) }

func pushClamped(_ value: Int, into vec: inout [Int]) {
    vec.append(max(-256, min(256, value)))
}

var vec: [Int] = []
for p in pts { pushClamped(p.0, into: &vec); pushClamped(p.1, into: &vec) }
pushClamped(Int(((bb.midX - 0.5) * 512).rounded()), into: &vec)
pushClamped(Int(((bb.midY - 0.5) * 512).rounded()), into: &vec)
pushClamped(Int((bw * 512).rounded()), into: &vec)
pushClamped(Int((bh * 512).rounded()), into: &vec)

for i in 0..<5 {
    for j in (i + 1)..<5 {
        let dx = Double(pts[i].0 - pts[j].0)
        let dy = Double(pts[i].1 - pts[j].1)
        pushClamped(Int((sqrt(dx * dx + dy * dy) / 4.0).rounded()), into: &vec)
    }
}
while vec.count < 24 { vec.append(0) }
let ds = Array(vec[14..<24])
for k in 0..<8 {
    let a = Double(ds[k])
    let b = Double(max(1, abs(ds[(k + 3) % 10])))
    pushClamped(Int(((a * 256) / b).rounded()), into: &vec)
}

let cx = Int((bb.midX * 160).rounded())
let cy = Int(((1.0 - bb.midY) * 120).rounded())
emit(1, cx, cy, Array(vec.prefix(32)))
