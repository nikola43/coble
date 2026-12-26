import CoreGraphics
import Foundation
// shot.swift <process name>: ids and frames of its windows
let want = CommandLine.arguments[1]
let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
for w in list where (w[kCGWindowOwnerName as String] as? String)?.lowercased().contains(want.lowercased()) == true {
  let b = w[kCGWindowBounds as String] as! [String: Any]
  print(w[kCGWindowNumber as String]!, w[kCGWindowLayer as String]!, b["X"]!, b["Y"]!, b["Width"]!, b["Height"]!, w[kCGWindowIsOnscreen as String] ?? 0, w[kCGWindowOwnerPID as String]!, w[kCGWindowName as String] ?? "")
}
