// Turns the desktop icon into an opaque square: iOS rejects transparency and
// rounds the corners itself. Usage: swift icon.swift <source.png> <output.png>
import AppKit

let side = 1024.0
/// Pushes the desktop icon's outline just outside the square.
let zoom = 1.03
let background = CGColor(srgbRed: 0.125, green: 0.118, blue: 0.118, alpha: 1)

let arguments = CommandLine.arguments
guard arguments.count == 3,
      let image = NSImage(contentsOfFile: arguments[1])?
          .cgImage(forProposedRect: nil, context: nil, hints: nil),
      let context = CGContext(
          data: nil, width: Int(side), height: Int(side), bitsPerComponent: 8, bytesPerRow: 0,
          space: CGColorSpace(name: CGColorSpace.sRGB)!,
          bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
else { fatalError("could not read the icon") }

context.setFillColor(background)
context.fill(CGRect(x: 0, y: 0, width: side, height: side))
context.interpolationQuality = .high
let inset = side * (1 - zoom) / 2
context.draw(image, in: CGRect(x: inset, y: inset, width: side * zoom, height: side * zoom))

let png = NSBitmapImageRep(cgImage: context.makeImage()!).representation(using: .png, properties: [:])!
try png.write(to: URL(fileURLWithPath: arguments[2]))
