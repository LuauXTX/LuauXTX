local gfx = require("@xtx/gfx")
return {
    readText=gfx.getClipboardText, writeText=gfx.setClipboardText,
    readImage=gfx.getClipboardImage, writeImage=gfx.setClipboardImage,
    readFiles=gfx.getClipboardFiles, writeFiles=gfx.setClipboardFiles,
}
