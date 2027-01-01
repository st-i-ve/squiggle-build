# Opens the built app on the build machine: does it start, stay open, save, and start again?
if (-not $env:GITHUB_ACTIONS) { throw "Only for the build machine: this replaces the notes folder." }
$out = "$PWD\..\out\slint"; $exe = "$PWD\target\release\notes-speedtest-slint.exe"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Shot($name) {
  $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
  $p = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($p); $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $p.Save("$out\$name.png"); $g.Dispose(); $p.Dispose()
}
$log = @()
function Go($x, $y) { [void][Win]::SetCursorPos($x, $y); [Win]::mouse_event(1, 1, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60 }
function Down { [Win]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero) }
function Up { [Win]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero) }
function Click($x, $y) { Go $x $y; Down; Start-Sleep -Milliseconds 40; Up }
function Send($k) { [System.Windows.Forms.SendKeys]::SendWait($k) }
# What the mouse does, on a screen of 1024 x 768.
function Try-Mouse($name, $i) {
  if ($i -eq 1) {
    Click 380 543; Shot "$name-tick-1"; Shot "$name-tick-2"; Shot "$name-tick-3"; Shot "$name-tick-4"
    Click 28 700; Start-Sleep 1; Shot "$name-account"; Send '{ESC}'; Start-Sleep -Milliseconds 400
    Send '^,'; Start-Sleep 1; Shot "$name-settings"
    # Another font, by mouse: it has to be in the settings and on the page.
    Click 720 274; Start-Sleep -Milliseconds 700; Shot "$name-accent-blue"; $script:log += "accent: $((Get-Content "$home_\settings.json" -Raw | ConvertFrom-Json).accent)"; Click 630 274; Start-Sleep -Milliseconds 400
    Click 870 367; Start-Sleep -Milliseconds 700; Shot "$name-font-menu"; Send '{DOWN}{DOWN}{DOWN}{DOWN}{DOWN}'; Start-Sleep -Milliseconds 400; Shot "$name-font-try"; Send '{ENTER}'; Start-Sleep 2; Shot "$name-font"
    $script:log += "font chosen by mouse: $((Get-Content "$home_\settings.json" -Raw | ConvertFrom-Json).font)"
    Click 1000 640; Start-Sleep 1; Shot "$name-settings-closed"
    foreach ($n in 1, 2, 3) {
      $a = [Win]::GetForegroundWindow() -eq $p.MainWindowHandle
      Send '^k'; Start-Sleep -Milliseconds 500; Send 'trip'; Start-Sleep 1; Shot "$name-search-$n"; $b = [Win]::GetForegroundWindow() -eq $p.MainWindowHandle
      $script:log += "search ${n}: the window has the keyboard before $a, after $b"
      Send '{ESC}'; Start-Sleep -Milliseconds 400
      if ([Win]::GetForegroundWindow() -ne $p.MainWindowHandle) { [void][Win]::SetForegroundWindow($p.MainWindowHandle) }
    }
    Click 360 18; Start-Sleep 1; Shot "$name-crumb"
    Click 360 18; Start-Sleep 1; Shot "$name-crumb-back"
    Click 28 700; Start-Sleep -Milliseconds 600; Click 80 662; Start-Sleep 3; Shot "$name-create-account"
  }
  if ($i -eq 2) {
    # The size of everything, by its keys. And the switch and the choices in the settings on their way.
    Send '^='; Start-Sleep -Milliseconds 900; Send '^='; Start-Sleep 1; Shot "$name-scale-125"; Send '^0'; Start-Sleep 1; Shot "$name-scale-100"
    $script:log += "size after Ctrl 0: $((Get-Content "$home_\settings.json" -Raw | ConvertFrom-Json).scale)"
    Send '^,'; Start-Sleep 1; Click 160 424; Start-Sleep -Milliseconds 500; Click 890 155; Shot "$name-switch-1"; Shot "$name-switch-2"; Start-Sleep -Milliseconds 500; Shot "$name-switch-3"; Send '{ESC}'; Start-Sleep -Milliseconds 500
    # The tree: the arrow at the right of the first page.
    Click 290 288; Start-Sleep 1; Shot "$name-tree-closed"; Click 290 288; Start-Sleep 1; Shot "$name-tree-open"
  }
  if ($i -eq 3) {
    # The first entry of a table gets the Open button, and its page has its fields. What is typed there is in the table.
    Go 420 485; Go 425 487; Start-Sleep -Milliseconds 500; Shot "$name-open-button"
  }
  if ($i -eq 14) {
    # An entry without a page: a click on it makes one.
    Go 420 662; Click 421 664; Start-Sleep 2; Shot "$name-entry"
    Click 640 300; Start-Sleep 1; Shot "$name-entry-menu"; Send '{ESC}'; Start-Sleep -Milliseconds 400
    $script:log += "pages after opening an entry: $((Get-Content "$home_\library.json" -Raw | ConvertFrom-Json).pages.Count)"
  }
  if ($i -eq 17) {
    Send '^\'; Start-Sleep 1; Go 18 396; Go 20 398; Start-Sleep 1; Shot "$name-rail"
    Click 120 440; Shot "$name-rail-glide"; Start-Sleep 1; Shot "$name-rail-there"
  }
  if ($i -eq 22) {
    Go 450 240; Go 455 245; Start-Sleep -Milliseconds 500; Shot "$name-ports"
    Go 554 245; Start-Sleep -Milliseconds 300; Down; Go 640 240; Go 790 240; Go 840 245; Start-Sleep -Milliseconds 400; Shot "$name-pulling"; Up; Start-Sleep -Milliseconds 500; Shot "$name-joined"
    Send '^z'; Start-Sleep -Milliseconds 400; Go 672 396; Go 673 396; Start-Sleep -Milliseconds 500; Shot "$name-crossing"
    Click 672 396; Start-Sleep 1; Go 672 640; Start-Sleep -Milliseconds 500; Shot "$name-crossing-joined"
  }
  if ($i -eq 4) {
    # The wall of sticky notes: a new one is written, one is opened, and one is dragged to another place.
    Send '^+y'; Start-Sleep 1; Shot "$name-stickies"
    Send 'n'; Start-Sleep -Milliseconds 600; Send 'Bake a cake{ENTER}'; Send '[] flour{ENTER}butter'; Start-Sleep -Milliseconds 500; Shot "$name-sticky-new"; Send '{ESC}'; Start-Sleep -Milliseconds 600; Shot "$name-sticky-done"
    Go 540 325; Start-Sleep -Milliseconds 200; Down; Go 560 340; Go 640 475; Go 840 480; Start-Sleep -Milliseconds 400; Shot "$name-sticky-drag"; Up; Start-Sleep -Milliseconds 600; Shot "$name-sticky-dropped"
    Go 450 230; Start-Sleep -Milliseconds 500; Shot "$name-sticky-over"; Start-Sleep 1
    $script:log += "sticky notes on disk: $((Get-Content "$home_\stickies.json" -Raw -Encoding utf8 | ConvertFrom-Json).notes.Count)"
  }
  if ($i -eq 11) {
    # Alt S made a whiteboard inside this page. A right click offers the sticky notes.
    Go 600 300; [Win]::mouse_event(8, 0, 0, 0, [UIntPtr]::Zero); [Win]::mouse_event(16, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 600; Shot "$name-board-menu"; Click 680 400; Start-Sleep 1; Shot "$name-board-pick"
    Click 300 300; Start-Sleep 1; Shot "$name-board-stuck"
    # The chevron at the top left goes back to the page.
    Go 348 100; Go 350 102; Start-Sleep 1; Shot "$name-board-back"; Click 350 102; Start-Sleep 1; Shot "$name-board-left"
    $script:log += "copy of the page from before 1.0: $(Test-Path "$home_\before-1.0\*.json")"
  }
  if ($i -eq 12) {
    Send '^{END}{ENTER}/whitebo'; Start-Sleep -Milliseconds 700; Shot "$name-slash-board"; Send '{ENTER}'; Start-Sleep 2; Shot "$name-board-card"
    # The panel belongs to the page: in the list of pages it is gone, and comes back with the page.
    Click 829 18; Start-Sleep 1; Shot "$name-panel"; Click 360 18; Start-Sleep 1; Shot "$name-panel-away"
  }
  if ($i -eq 23) {
    # A box on the board is at 163 + 0.98 x, 152 + 0.98 y. First a node is moved, and its lines come along.
    Go 491 169; Start-Sleep -Milliseconds 200; Down; Go 485 150; Go 470 130; Go 465 120; Start-Sleep -Milliseconds 300; Shot "$name-moving"; Up; Send '^z'; Start-Sleep -Milliseconds 400; Shot "$name-undone"
    # A number is pulled to the side: everything after it changes.
    Go 270 205; Start-Sleep -Milliseconds 200; Down; Go 276 205; Go 300 205; Go 330 205; Start-Sleep -Milliseconds 300; Shot "$name-number"; Up; Start-Sleep -Milliseconds 300
    # What Subtract does is a list.
    Click 750 232; Start-Sleep -Milliseconds 600; Shot "$name-choices"; Send '{ENTER}'; Start-Sleep -Milliseconds 500; Shot "$name-chosen"
    # A line out of a socket, let go over nothing, asks for a node.
    Go 349 312; Start-Sleep -Milliseconds 200; Down; Go 380 340; Go 620 500; Go 650 520; Start-Sleep -Milliseconds 300; Shot "$name-wire"; Up; Start-Sleep -Milliseconds 700; Shot "$name-offers"
    Send 'tot'; Start-Sleep -Milliseconds 500; Shot "$name-seek"; Send '{ENTER}'; Start-Sleep -Milliseconds 600; Shot "$name-added"
    Send '{ESC}{ESC}'; Send '^a'; Start-Sleep -Milliseconds 500; Shot "$name-all"; Send '{DEL}'; Start-Sleep -Milliseconds 300
    # A mind map in other colours: the button in its bar has them.
    Send 'm'; Click 500 440; Start-Sleep 1; Shot "$name-map"; Click 491 345; Start-Sleep -Milliseconds 700; Shot "$name-map-bar"; Click 518 345; Start-Sleep -Milliseconds 700; Shot "$name-map-colors"; Send '{ESC}'
    # A box with one below it goes where it is dragged, and the one below comes along.
    Click 695 440; Start-Sleep -Milliseconds 300; Send '{TAB}'; Start-Sleep -Milliseconds 400; Send 'Below{ESC}'; Start-Sleep -Milliseconds 500; Shot "$name-map-child"
    Go 695 440; Start-Sleep -Milliseconds 200; Down; Go 690 470; Go 660 540; Go 640 590; Start-Sleep -Milliseconds 300; Shot "$name-map-drag"; Up; Start-Sleep -Milliseconds 600; Shot "$name-map-dragged"; Send '{ESC}'
    Send 'p'; Start-Sleep -Milliseconds 500; Click 338 640; Start-Sleep -Milliseconds 300
    foreach ($y in 120, 160, 200) { Go 200 $y; Down; Go 260 ($y + 15); Go 330 $y; Go 400 ($y + 15); Up; Start-Sleep -Milliseconds 200 }
    Shot "$name-pen"; Send '{ESC}'
    Send '^,'; Start-Sleep 1; Click 160 458; Start-Sleep -Milliseconds 600; Shot "$name-board-settings"; Send '{ESC}'; Start-Sleep -Milliseconds 400
  }
}
Set-DisplayResolution -Width 1600 -Height 1000 -Force -EA SilentlyContinue
Add-Type 'using System; using System.Runtime.InteropServices; public class Win { [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y); [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e); [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n); [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h); [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int t, bool r); [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, int[] r); [DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint a, uint b, IntPtr c, uint d); }'
# Windows' "Animation effects", which are off on some build machines.
[void][Win]::SystemParametersInfo(0x1043, 0, [IntPtr]1, 3)
$home_ = "$env:APPDATA\notes-speedtest-slint"
# One part, or all of them: base, light, dark, spaces, tasks.
$part = $env:PICTURES
if (-not $part -or $part -eq 'base') {
foreach ($r in 'software', 'skia-software') {
  $p = Start-Process $exe -ArgumentList '--renderer', $r, '--bench', "$out\bench-$r.json" -PassThru
  if (-not $p.WaitForExit(110000)) { $p.Kill(); $log += "bench $r TIMEOUT" } else { $log += "bench $r exit $($p.ExitCode)" }
}
$home_ = "$env:APPDATA\notes-speedtest-slint"
foreach ($n in 1, 2, 3) {
  if ($n -eq 2) {
    # Notes as version 0.3 left them: every marked word must still be there after two starts.
    Remove-Item $home_ -Recurse -Force -EA SilentlyContinue
    Copy-Item "$PWD\..\.github\old-notes" $home_ -Recurse
  }
  $p = Start-Process $exe -ArgumentList '--renderer', 'skia-software' -PassThru
  Start-Sleep 1; $p.Refresh(); [void][Win]::ShowWindow($p.MainWindowHandle, 3)
  if ($n -eq 1) { Start-Sleep -Milliseconds 300; Shot 'login-early' }
  Start-Sleep 5; Shot "start-$n"
  if ($p.HasExited) { $log += "start $n CRASHED exit $($p.ExitCode)" } else { $log += "start $n stayed open"; [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(8000)) { $p.Kill(); $log += "start $n did not close" } }
}
$files = Get-ChildItem $home_ -Recurse -File -EA SilentlyContinue
$new = ($files | Where-Object { $_.Name -match '^[0-9a-f]{32}\.json$' } | Get-Content -Raw -Encoding utf8) -join "`n"
$all = ($files | Where-Object Extension -eq '.json' | Get-Content -Raw -Encoding utf8) -join "`n"
$count = [int](Get-Content "$home_\WORDS"); $lost = @(1..$count | ForEach-Object { 'KEEPME{0:d3}' -f $_ } | Where-Object { $new -notmatch $_ })
$log += "old notes: $($count - $lost.Count) of $count marked words are in converted pages; missing: $($lost -join ' ')"
$log += "broken page still there: $($all -match 'KEEPBROKEN'); other letters kept: $($new.Contains([string][char]0x65E5 + [char]0x672C))"
$log += Get-ChildItem "$env:APPDATA\notes-speedtest-slint" -Recurse -File -EA SilentlyContinue | ForEach-Object { "$($_.Name) $($_.Length)" }
}
# Sample notes, one picture of each kind of page.
Remove-Item $home_ -Recurse -Force -EA SilentlyContinue; Copy-Item "$PWD\..\.github\showcase" $home_ -Recurse
$keys = @{ '10' = 'fn main{(}{) }{{}{ENTER}let word = vec{[}1, 2{]};{ENTER}wo'; '11' = '%s' }
foreach ($look in $(if ($part) { @($part) -match 'light|dark' } else { 'light', 'dark' })) {
  # The clicks on the sidebar count from the pages; the part about workspaces has the last pages.
  $i = 0; "{`"theme`": `"$look`", `"recents`": $(($look -eq 'dark').ToString().ToLower())}" | Set-Content "$home_\settings.json" -Encoding utf8
  foreach ($id in Get-Content "$home_\$(if ($look -eq 'dark') { 'DARK' } else { 'ORDER' })") {
    $i++; $lib = Get-Content "$home_\library.json" -Raw -Encoding utf8 | ConvertFrom-Json -Depth 50
    Remove-Item "$home_\tabs.json" -EA SilentlyContinue # else the tab that was open comes back
    $lib.current = $id; $lib | ConvertTo-Json -Depth 50 | Set-Content "$home_\library.json" -Encoding utf8
    $p = Start-Process $exe -ArgumentList '--renderer', 'skia-software' -PassThru
    if ($i -eq 1) { foreach ($s in 1..14) { Start-Sleep -Milliseconds 60; Shot "$look-splash-$s" } }
    Start-Sleep 1; $p.Refresh(); [void][Win]::ShowWindow($p.MainWindowHandle, 3); Start-Sleep 3; Shot "$look-$i"
    if ($look -eq 'light' -and $keys["$i"]) {
      [void][Win]::SetForegroundWindow($p.MainWindowHandle); [System.Windows.Forms.SendKeys]::SendWait($keys["$i"]); Start-Sleep 2; Shot "$look-$i-keys"
    }
    if ($look -eq 'light') { [void][Win]::SetForegroundWindow($p.MainWindowHandle); Try-Mouse $look $i }
    if ($p.HasExited) { $log += "$look $i CRASHED exit $($p.ExitCode)" } else { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(6000)) { $p.Kill(); $log += "$look $i did not close" } }
  }
}

# An import without a window: into a folder of its own, then into the notes, where it replaces a page.
if (-not $part -or $part -eq 'tasks') {
  Remove-Item $home_ -Recurse -Force -EA SilentlyContinue; Copy-Item "$PWD\..\.github\showcase" $home_ -Recurse
  $zip = "$PWD\notes-model\tests\data\notion-html.zip"; $trips = ((Get-Content "$home_\library.json" -Raw -Encoding utf8 | ConvertFrom-Json).pages | Where-Object title -eq 'Trips').uid
  $log += (& $exe --import $zip --into "$env:TEMP\aside" | Out-String).Trim() -replace '\s*\n', '; '
  $log += "in the notes meanwhile: $(@(Get-ChildItem "$home_\pages").Count) pages, aside: $(@(Get-ChildItem "$env:TEMP\aside\pages").Count)"
  $log += (& $exe --import $zip --replaces $trips | Out-String).Trim() -replace '\s*\n', '; '
  $l = Get-Content "$home_\library.json" -Raw -Encoding utf8 | ConvertFrom-Json
  $log += "pages now $($l.pages.Count), files $(@(Get-ChildItem "$home_\pages").Count), Trips in the Trash: $(($l.pages | Where-Object uid -eq $trips).trashed), others in the Trash: $(@($l.pages | Where-Object { $_.trashed -and $_.uid -ne $trips }).Count)"
}
# A page tree that is closed and opened, and the tasks of a new project.
if (-not $part -or $part -eq 'tasks') {
  Remove-Item $home_ -Recurse -Force -EA SilentlyContinue; Copy-Item "$PWD\..\.github\showcase" $home_ -Recurse
  '{"theme": "dark", "recents": false}' | Set-Content "$home_\settings.json" -Encoding utf8
  $p = Start-Process $exe -ArgumentList '--renderer', 'skia-software' -PassThru; Start-Sleep 2; $p.Refresh(); [void][Win]::ShowWindow($p.MainWindowHandle, 3); Start-Sleep 3
  [void][Win]::SetForegroundWindow($p.MainWindowHandle); Go 200 227; Start-Sleep -Milliseconds 800; Shot 'tasks-tree'
  Click 246 227; Start-Sleep 1; Shot 'tasks-tree-closed'; Click 290 288; Start-Sleep 1; Shot 'tasks-tree-open'
  Send '^n'; Start-Sleep 1; Send 'Farm app{ENTER}'; Send '/tasks'; Start-Sleep -Milliseconds 700; Shot 'tasks-slash'
  Send '{ENTER}'; Start-Sleep 2; Shot 'tasks-new'
  # What the page says about its tasks: the stages in their order, and the stage of each task.
  function Tasks($what) {
    Start-Sleep 2; $page = Get-ChildItem "$home_\pages\*.json" | Sort-Object LastWriteTime | Select-Object -Last 1 | Get-Content -Raw -Encoding utf8 | ConvertFrom-Json -Depth 60
    $data = ($page.blocks | Where-Object type -eq 'database').data; $stage = $data.properties | Where-Object type -eq 'status' | Select-Object -First 1
    $in = $data.rows | ForEach-Object { $v = $_.cells."$($stage.id)"; ($stage.options | Where-Object id -eq $v).name }
    $script:log += "${what}: stages $(($stage.options.name) -join ', '); tasks in $($in -join ', ')"
  }
  Tasks 'new'
  Go 800 347; Start-Sleep -Milliseconds 300; Down; Go 780 350; Go 700 355; Go 560 350; Go 470 345; Start-Sleep -Milliseconds 500; Shot 'tasks-card-moving'; Up; Start-Sleep 1; Shot 'tasks-card-moved'; Tasks 'card dragged to Backlog'
  Go 676 305; Start-Sleep -Milliseconds 300; Down; Go 660 306; Go 600 307; Go 450 306; Go 390 305; Start-Sleep -Milliseconds 500; Shot 'tasks-stage-moving'; Up; Start-Sleep 1; Shot 'tasks-stage-moved'; Tasks 'To do dragged to the front'
  Click 746 263; Start-Sleep 1; Shot 'tasks-stages'; Send '{ESC}'; Start-Sleep -Milliseconds 500
  Click 416 263; Start-Sleep 1; Shot 'tasks-open'; Click 596 263; Start-Sleep 1; Shot 'tasks-views'; Send '{ESC}'; Start-Sleep -Milliseconds 500
  if ($p.HasExited) { $log += "tasks CRASHED exit $($p.ExitCode)" } else { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(6000)) { $p.Kill(); $log += 'tasks did not close' } }
}

# Workspaces, pictures and the password, with the mouse and the keys.
if (-not $part -or $part -eq 'spaces') {
  Remove-Item $home_ -Recurse -Force -EA SilentlyContinue; Copy-Item "$PWD\..\.github\showcase" $home_ -Recurse
  '{"theme": "dark"}' | Set-Content "$home_\settings.json" -Encoding utf8
  $face = New-Object System.Drawing.Bitmap 600, 300; $g = [System.Drawing.Graphics]::FromImage($face); $g.Clear([System.Drawing.Color]::Teal)
  $g.FillEllipse([System.Drawing.Brushes]::Orange, 200, 50, 200, 200); $face.Save("$env:PUBLIC\face.png"); $g.Dispose(); $face.Dispose()
  function App { Get-Process notes-speedtest-slint -EA SilentlyContinue | Sort-Object StartTime | Select-Object -Last 1 }
  function List { Get-Content "$home_\spaces.json" -Raw -Encoding utf8 | ConvertFrom-Json }
  function Front { $a = App; if ($a) { [void][Win]::SetForegroundWindow($a.MainWindowHandle) } }
  function Where-Is { $a = App; $a.Refresh(); $r = New-Object int[] 4; [void][Win]::GetWindowRect($a.MainWindowHandle, $r); "$($r -join ' ') maximised $([Win]::IsZoomed($a.MainWindowHandle)) in front $([Win]::GetForegroundWindow() -eq $a.MainWindowHandle)" }
  # Goes on once another process has the window, which is what a change of workspace is.
  function Changed($old, $what) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.Elapsed.TotalSeconds -lt 25 -and -not $old.HasExited) { Start-Sleep -Milliseconds 100 }
    $time = [int]$clock.ElapsedMilliseconds; Start-Sleep 1; $script:log += "new window: $(Where-Is)"; Front; $all = @(Get-Process notes-speedtest-slint -EA SilentlyContinue)
    $script:log += "${what}: old window gone $($old.HasExited) after $time ms, windows now $($all.Count), current $((List).current)"
  }
  $before = @(Get-ChildItem "$home_\pages").Count
  $p = Start-Process $exe -ArgumentList '--renderer', 'skia-software' -PassThru; Start-Sleep 2; $p.Refresh(); [void][Win]::ShowWindow($p.MainWindowHandle, 3); Start-Sleep 3; Front
  Shot 'spaces-recents'; Click 28 700; Start-Sleep 1; Shot 'spaces-menu'
  Click 80 555; Start-Sleep 1; Send 'Work'; Start-Sleep -Milliseconds 400; Shot 'spaces-new'
  Send '{ENTER}'; Start-Sleep -Milliseconds 250; Shot 'spaces-opening'; Changed $p 'made Work'; Shot 'spaces-work'
  $work = (List).current; $dir = "$home_\workspaces\$work"
  Send 'Hello from work'; Start-Sleep 2; $p = App
  $log += "maximised as before: see spaces-work. Text in the new folder: $([bool](Get-ChildItem "$dir\pages" | Select-String 'Hello from work' -List)), in the first one: $([bool](Get-ChildItem "$home_\pages" | Select-String 'Hello from work' -List)); pages in the first one $before before, $(@(Get-ChildItem "$home_\pages").Count) now"
  # Its picture, through the dialog of Windows. And the name.
  Send '^,'; Start-Sleep 1; Shot 'spaces-settings'; Click 160 256; Start-Sleep -Milliseconds 700; Shot 'spaces-general'
  Click 350 174; Start-Sleep 3; Shot 'spaces-dialog'; Set-Clipboard "$env:PUBLIC\face.png"; Send '^v'; Start-Sleep -Milliseconds 500; Send '{ENTER}'; Start-Sleep 2; Shot 'spaces-picture'
  Click 600 171; Start-Sleep -Milliseconds 300; Send '^a'; Send 'Work and play{ENTER}'; Start-Sleep -Milliseconds 600; Shot 'spaces-renamed'
  $own = (List).spaces | Where-Object id -eq $work; $log += "name: $($own.name); picture kept: $($own.picture -and (Test-Path "$home_\pictures\$($own.picture)"))"
  Click 160 290; Start-Sleep -Milliseconds 500; Shot 'spaces-sidebar'; Click 160 324; Start-Sleep -Milliseconds 700; Shot 'spaces-import'
  Click 200 86; Start-Sleep -Milliseconds 300; Send 'pass'; Start-Sleep -Milliseconds 600; Shot 'spaces-search'; Send '{ESC}'; Start-Sleep -Milliseconds 400
  # The user's own picture, then an account.
  Click 160 156; Start-Sleep -Milliseconds 600; Click 350 174; Start-Sleep 3; Set-Clipboard "$env:PUBLIC\face.png"; Send '^v'; Start-Sleep -Milliseconds 500; Send '{ENTER}'; Start-Sleep 2; Shot 'spaces-person'
  $log += "picture of the user: $([bool](List).person)"
  Send '{ESC}'; Start-Sleep -Milliseconds 500; Click 28 700; Start-Sleep -Milliseconds 600; Click 80 662; Start-Sleep 3
  Send 'robin{ENTER}'; Start-Sleep -Milliseconds 500; Send 'first-word{ENTER}'; Start-Sleep 4; Shot 'spaces-account'
  $log += "account in the first folder: $((Get-Content "$home_\account.json" -Raw) -match 'argon2id'), in the new one: $(Test-Path "$dir\account.json")"
  # Back to the first one: the password was given, so nobody asks again.
  Front; Click 28 700; Start-Sleep 1; Shot 'spaces-menu-two'; Send '{ESC}'; Start-Sleep -Milliseconds 500
  # From a small window, which the other one has to be exactly like.
  $p = App; [void][Win]::ShowWindow($p.MainWindowHandle, 9); [void][Win]::MoveWindow($p.MainWindowHandle, 60, 40, 900, 640, $true); Start-Sleep 1; $log += "old window: $(Where-Is)"
  Click 88 652; Start-Sleep 1; Shot 'spaces-menu-small'; Click 140 445; Changed $p 'back to the first'; Shot 'spaces-home-small'
  [void][Win]::ShowWindow((App).MainWindowHandle, 3); Start-Sleep 1; Shot 'spaces-home'
  # Another password. The fields come one below the other.
  Send '^,'; Start-Sleep 1; Click 160 156; Start-Sleep -Milliseconds 500; Click 900 282; Start-Sleep -Milliseconds 700
  $hash = (Get-Content "$home_\account.json" -Raw | ConvertFrom-Json).password
  Click 770 286; Send 'wrong'; Click 770 330; Send 'second-word'; Click 770 374; Send 'second-word{ENTER}'; Start-Sleep -Milliseconds 300; Click 890 422; Start-Sleep 2; Shot 'spaces-password-wrong'
  $log += "a wrong old password changes nothing: $($hash -eq (Get-Content "$home_\account.json" -Raw | ConvertFrom-Json).password)"
  Click 770 286; Send '^a'; Send 'first-word'; Start-Sleep -Milliseconds 200; Click 890 422; Start-Sleep 2; Shot 'spaces-password-set'
  $log += "another password is set: $($hash -ne (Get-Content "$home_\account.json" -Raw | ConvertFrom-Json).password)"
  # Out of the list, and gone for good.
  Click 160 256; Start-Sleep -Milliseconds 700; Shot 'spaces-list'; Click 805 342; Start-Sleep -Milliseconds 700; Shot 'spaces-removed'
  $log += "removed: $(((List).spaces | Where-Object id -eq $work).removed), its folder is still there: $(Test-Path $dir)"
  $p = App; [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(8000)) { $p.Kill(); $log += 'did not close' }
  $p = Start-Process $exe -ArgumentList '--renderer', 'skia-software' -PassThru; Start-Sleep 2; $p.Refresh(); [void][Win]::ShowWindow($p.MainWindowHandle, 3); Start-Sleep 3; Front; Shot 'spaces-locked'
  Send 'second-word{ENTER}'; Start-Sleep 4; Shot 'spaces-unlocked'; Send '^,'; Start-Sleep 1; Click 160 256; Start-Sleep -Milliseconds 700; Shot 'spaces-again'
  Click 760 482; Start-Sleep -Milliseconds 700; Shot 'spaces-ask'; Send '{TAB}{ENTER}'; Start-Sleep 2; Shot 'spaces-deleted'
  $log += "deleted: folder there $(Test-Path $dir), in the list $([bool]((List).spaces | Where-Object id -eq $work)); pages of the first one: $(@(Get-ChildItem "$home_\pages").Count)"
  $p = App; if ($p) { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(6000)) { $p.Kill() } } else { $log += 'spaces CRASHED' }
  # The sign for syncing: on its way, done, and without a server.
  New-Item -ItemType Directory "$home_\sync" -Force | Out-Null; [IO.File]::WriteAllText("$home_\sync\server.json", '{"address":"127.0.0.1:8484","token":"notes_x"}')
  $fake = Start-Process python "$PWD\..\.github\fake-sync.py", "$out\fake-sync.log" -PassThru -WindowStyle Hidden; Start-Sleep 2
  $p = Start-Process $exe -ArgumentList '--renderer', 'skia-software' -PassThru; Start-Sleep 2; $p.Refresh(); [void][Win]::ShowWindow($p.MainWindowHandle, 3); Start-Sleep 3; Front
  Send 'second-word{ENTER}'; foreach ($n in 1..6) { Start-Sleep -Milliseconds 900; Shot "sync-sign-$n" }
  Start-Sleep 25; foreach ($n in 1..6) { Shot "sync-sign-done-$n"; Start-Sleep -Milliseconds 1100 }; $log += "signs done at $(Get-Date -Format HH:mm:ss)"; Stop-Process $fake; Start-Sleep 9; Shot 'sync-sign-offline'
  Send '^,'; Start-Sleep 1; Click 160 558; Start-Sleep 1; Shot 'about'
  [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(6000)) { $p.Kill() }
}
# One account on a server of its own: made with the code, used by a second PC, and its password changed.
if (-not $part -or $part -eq 'account') {
  $server = "$PWD\target\release\notes-server.exe"; $data = "$env:TEMP\notes-data"
  Remove-Item $data -Recurse -Force -EA SilentlyContinue
  $code = (& $server --data $data account code 2>$null | Out-String).Trim(); $log += "code: $($code -match '^[A-Z2-9]{4}-[A-Z2-9]{4}-[A-Z2-9]{4}$')"
  $serving = Start-Process $server -ArgumentList '--data', $data, 'serve', '--listen', '127.0.0.1:8484' -PassThru -WindowStyle Hidden; Start-Sleep 2
  function Fresh { Remove-Item $home_ -Recurse -Force -EA SilentlyContinue; Open }
  function Open {
    $script:p = Start-Process $exe -ArgumentList '--renderer', 'skia-software' -PassThru; Start-Sleep 2; $script:p.Refresh()
    [void][Win]::ShowWindow($script:p.MainWindowHandle, 3); Start-Sleep 4; [void][Win]::SetForegroundWindow($script:p.MainWindowHandle)
  }
  function Close { if ($script:p.HasExited) { $script:log += 'account CRASHED' } else { [void]$script:p.CloseMainWindow(); if (-not $script:p.WaitForExit(8000)) { $script:p.Kill(); $script:log += 'account did not close' } } }
  function Account { Get-Content "$home_\account.json" -Raw -EA SilentlyContinue | ConvertFrom-Json }
  function Pages { @(Get-ChildItem "$home_\pages" -File -EA SilentlyContinue).Count }
  # The first PC. The link is found with the Tab key: name, password, eye, button, link.
  Fresh; Shot 'account-first'
  Send '{TAB}{TAB}{TAB}{TAB}{ENTER}'; Start-Sleep 1; Shot 'account-log-in'
  Send '127.0.0.1:8484{ENTER}'; Send 'robin@example.com{ENTER}'; Send 'maple-river-9{ENTER}'; Start-Sleep 2; Shot 'account-code'
  Send "$code{ENTER}"; Send '{TAB}{ENTER}'; Start-Sleep 8; Shot 'account-in'
  $log += "first PC: email $((Account).email), name $((Account).name), connected $(Test-Path "$home_\sync\server.json"), pages $(Pages)"
  Send '^n'; Start-Sleep 1; Send 'Written on the first{ENTER}'; Send 'KEEPTHIS'; Start-Sleep 12
  Send '^,'; Start-Sleep 1; Click 160 156; Start-Sleep 1; Shot 'account-settings'; Close
  # The second PC: a wrong password first.
  Fresh; Send '{TAB}{TAB}{TAB}{TAB}{ENTER}'; Start-Sleep 1
  Send '127.0.0.1:8484{ENTER}'; Send 'robin@example.com{ENTER}'; Send 'not-this-one{ENTER}'; Start-Sleep 4; Shot 'account-wrong'
  $log += "a wrong password makes no account: $(-not (Test-Path "$home_\account.json"))"
  Send '^a'; Send 'maple-river-9{ENTER}'; Start-Sleep 10; Shot 'account-second'
  $log += "second PC: email $((Account).email), pages $(Pages), has what the first wrote: $([bool](Get-ChildItem "$home_\pages" | Select-String 'KEEPTHIS' -List))"
  Close; Open; Shot 'account-locked'; Send 'maple-river-9{ENTER}'; Start-Sleep 4; Shot 'account-again'; Close
  # The Sync dialog of a PC that has notes and an account of its own.
  Fresh; Send 'Robin{ENTER}'; Send 'maple-river-9{ENTER}'; Start-Sleep 5; Send '^,'; Start-Sleep 1; Click 160 156; Start-Sleep 1; Shot 'account-alone'
  Click 868 384; Start-Sleep 1; Shot 'account-dialog'; Send '127.0.0.1:8484{ENTER}'; Send 'robin@example.com{ENTER}'; Send 'maple-river-9{ENTER}'; Start-Sleep 6; Shot 'account-joined'
  $log += "joined in the dialog: email $((Account).email), connected $(Test-Path "$home_\sync\server.json")"; Close
  # A PC that is connected with a token, as they all were before there were accounts. Another server, without an account.
  $other = "$env:TEMP\notes-other"; $token = (& $server --data $other token add Laptop 2>$null | Out-String).Trim()
  $second = Start-Process $server -ArgumentList '--data', $other, 'serve', '--listen', '127.0.0.1:8485' -PassThru -WindowStyle Hidden; Start-Sleep 2
  Fresh; Send 'Robin{ENTER}'; Send 'maple-river-9{ENTER}'; Start-Sleep 5; Close
  New-Item -ItemType Directory "$home_\sync" -Force | Out-Null; [IO.File]::WriteAllText("$home_\sync\server.json", "{`"address`":`"127.0.0.1:8485`",`"token`":`"$token`"}")
  Open; Send 'maple-river-9{ENTER}'; Start-Sleep 6; Send '^,'; Start-Sleep 1; Click 160 156; Start-Sleep 1; Shot 'account-offer'
  Click 868 384; Start-Sleep 1; Click 770 380; Send 'robin@example.com'; Click 770 424; Send 'not-this-one'; Start-Sleep -Milliseconds 300; Shot 'account-typed'; Click 890 472; Start-Sleep 4; Shot 'account-share-wrong'
  $log += "a wrong password shares nothing: $((& $server --data $other account show | Out-String).Trim())"
  Click 770 424; Send '^a'; Send 'maple-river-9'; Start-Sleep -Milliseconds 300; Click 890 472; Start-Sleep 5; Shot 'account-shared'
  $log += "shared: $((& $server --data $other account show | Out-String).Trim()), here $((Account).email)"
  # Another password, here and on the server.
  Click 900 290; Start-Sleep -Milliseconds 700; Click 770 286; Send 'maple-river-9'; Click 770 330; Send 'birch-lake-42'; Click 770 374; Send 'birch-lake-42'; Start-Sleep -Milliseconds 300; Click 890 422; Start-Sleep 5; Shot 'account-changed'; $hash = (Account).password
  # And not at all while the server is away.
  Stop-Process $second; Start-Sleep 1; Click 900 290; Start-Sleep -Milliseconds 700; Click 770 286; Send 'birch-lake-42'; Click 770 330; Send 'third-word-7'; Click 770 374; Send 'third-word-7'; Start-Sleep -Milliseconds 300; Click 890 422; Start-Sleep 14; Shot 'account-away'
  $log += "without the server the password stays: $($hash -eq (Account).password)"; Close
  $second = Start-Process $server -ArgumentList '--data', $other, 'serve', '--listen', '127.0.0.1:8485' -PassThru -WindowStyle Hidden; Start-Sleep 2
  foreach ($word in 'maple-river-9', 'birch-lake-42') {
    Fresh; Send '{TAB}{TAB}{TAB}{TAB}{ENTER}'; Start-Sleep 1; Send '127.0.0.1:8485{ENTER}'; Send 'robin@example.com{ENTER}'; Send "$word{ENTER}"; Start-Sleep 10; Shot "account-with-$word"
    $log += "a new PC with ${word}: let in $(Test-Path "$home_\account.json"), name $((Account).name), pages $(Pages)"; Close
  }
  Stop-Process $second
  Stop-Process $serving; $log += "devices: $((& $server --data $data token list | Out-String).Trim() -replace '\s*\n', '; ')"
}
# Without a line there would be no file.
$log += 'done'; $log | Set-Content "$out\smoke.log"; $log
