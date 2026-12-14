local path = require("@luauxtx/system/path")
assert(path == require("@xtx/system/path"))
local function eq(actual, expected)
    assert(actual == expected, string.format("got %q, expected %q", actual, expected))
end

for _, pair in ipairs({
    {"", "."}, {".", "."}, {"a/..", "."}, {"a/../../b", "../b"},
    {"../../a/../b", "../../b"}, {"./src//backup/./scanner.luau", "src/backup/scanner.luau"},
    {"src/../main.luau", "main.luau"}, {"foo\\bar//baz", "foo/bar/baz"},
    {"/", "/"}, {"///", "/"}, {"///a//b", "/a/b"}, {"/../../one", "/one"},
    {"C:", "C:"}, {"C:foo\\..\\bar", "C:bar"}, {"C:../foo", "C:../foo"},
    {"C:foo/..", "C:"}, {"C:/", "C:/"}, {"D:\\..\\..\\a", "D:/a"},
    {"d:////a/../b/", "d:/b"}, {"C:/folder/..", "C:/"},
    {[[\\host\share\a\..\..\file]], "//host/share/file"},
    {"//host//share///", "//host/share"}, {"//host/share/../../", "//host/share"},
    {[[\\?\UNC\host\share\..\..\folder]], "//?/UNC/host/share/folder"},
    {[[\\?\C:\folder\..]], "//?/C:/"},
    {"./a b/é/文件", "a b/é/文件"},
}) do
    local normal = path.normalize(pair[1])
    eq(normal, pair[2])
    eq(path.normalize(normal), normal)
    eq(path.join(table.unpack(path.parts(pair[1]))), normal)
end

eq(path.join(), ".")
eq(path.join("", "file.txt"), "file.txt")
eq(path.join("", "", "x", "", "y", ""), "x/y")
eq(path.join("", "", ""), ".")
eq(path.join("", "/a", "/b/"), "/a/b")
eq(path.join("/", "one", "two"), "/one/two")
eq(path.join("/", "/", "/one/", "//two"), "/one/two")
eq(path.join("dir", "", "/", "file"), "dir/file")
eq(path.join("dir", "/nested", "..", "a"), "dir/a")
eq(path.join("C:/", "child", ".."), "C:/")
eq(path.join("C:", "folder", "x"), "C:folder/x")
eq(path.join("C:", "/folder", "x"), "C:/folder/x")
eq(path.join([[\\server\share]], "../path", "abc"), "//server/share/path/abc")
eq(path.join("a", "..", "b"), "b")

eq(table.concat(path.parts("src/backup/scanner.luau"), "|"), "src|backup|scanner.luau")
eq(table.concat(path.parts("/a//./b/../c"), "|"), "/|a|c")
eq(table.concat(path.parts("C:/dir\\file"), "|"), "C:/|dir|file")
eq(table.concat(path.parts("C:dir\\file"), "|"), "C:|dir|file")
eq(table.concat(path.parts("//server/share/dir"), "|"), "//server/share|dir")
eq(#path.parts(""), 0)
eq(path.parts("/")[1], "/")
assert(path.isAbsolute("/a") and path.isAbsolute("C:/") and path.isAbsolute([[\\host\share]]))
assert(not path.isAbsolute("C:foo") and not path.isAbsolute("../a"))
eq(path.dirname("/home"), "/")
eq(path.dirname("C:\\file.txt"), "C:/")
eq(path.dirname("C:file"), "C:")
eq(path.dirname([[\\srv\share\file.txt]]), "//srv/share")
eq(path.basename("C:\\folder\\"), "folder")
eq(path.basename("/"), "")
eq(path.extname("a/b.txt"), ".txt")

eq(path.relative("C:/Projects", "C:/Projects/Game/main.luau"), "Game/main.luau")
eq(path.relative("C:/Projects/Game", "c:\\projects\\Other"), "../Other")
eq(path.relative("/a/b", "/a/b/."), ".")
eq(path.relative("/a/b", "/a"), "..")
eq(path.relative("/", "/a/b"), "a/b")
eq(path.relative("/a", "/A"), "../A")
eq(path.relative("//HOST/share/one", [[\\host\SHARE\two]]), "../two")
eq(path.relative([[\\?\UNC\host\share\sub]], "//host/share/file"), "../file")
eq(path.relative([[\\?\C:\dir]], "C:/dir/file"), "file")
eq(path.relative("one/two", "one/other"), "../other")
for _, pair in ipairs({{"C:/x", "D:/x"}, {"//host/share", "//host/other"}, {"/a", "C:/b"}}) do
    local ok, message = pcall(path.relative, pair[1], pair[2])
    assert(not ok and tostring(message):find("different roots", 1, true))
end

local cwd = path.normalize(process.cwd())
eq(path.absolute(""), cwd)
eq(path.absolute("a/../not on disk"), path.join(cwd, "not on disk"))
eq(path.relative(cwd, "file"), "file")
eq(path.relative("child", path.join(cwd, "file")), "../file")
eq(path.absolute([[\\server\share\missing\..\x]]), "//server/share/x")
eq(path.absolute("C:/missing/../other"), "C:/other")
local drive = cwd:match("^%a:")
if drive then
    eq(path.absolute([[\rooted\test]]), drive .. "/rooted/test")
    local other = if drive:lower() == "c:" then "D:" else "C:"
    local onOther = path.absolute(other .. "does-not-exist")
    assert(onOther:sub(1, 3):lower() == other:lower() .. "/" and path.basename(onOther) == "does-not-exist")
    eq(path.absolute(drive .. "foo"), path.join(cwd, "foo"))
    eq(path.absolute(drive), cwd)
    eq(path.relative(drive .. "foo", drive .. "bar"), "../bar")
else
    assert(not pcall(path.absolute, "C:foo"))
end
process.chdir("child")
eq(path.absolute("."), path.join(cwd, "child"))
eq(path.absolute("../file"), path.join(cwd, "file"))
