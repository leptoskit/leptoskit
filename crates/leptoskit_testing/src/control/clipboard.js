// Keeps everything on this Mac's clipboard and puts each line of its input
// (Base64) there instead. Says "taken" once somebody reads it, and gives the
// clipboard back when the input ends.
ObjC.import("AppKit");
ObjC.import("stdlib");

const TEXT = "public.utf8-plain-text";
// Asks programs that keep what was copied to leave this out: https://nspasteboard.org
const PASSING = "org.nspasteboard.TransientType";
// Other devices of the same person share what is copied, but not this.
const ONLY_HERE = 1;

const board = $.NSPasteboard.generalPasteboard;
const input = $.NSFileHandle.fileHandleWithStandardInput;
const output = $.NSFileHandle.fileHandleWithStandardOutput;

const before = (ObjC.unwrap(board.pasteboardItems) || []).map((item) => {
	const copy = $.NSPasteboardItem.alloc.init;

	for (const type of ObjC.unwrap(item.types)) {
		const data = item.dataForType(type);

		if (!data.isNil()) {
			copy.setDataForType(data, type);
		}
	}

	return copy;
});

let words = null;
let mine = null;
let heard = "";

function say(word) {
	output.writeData($(`${word}\n`).dataUsingEncoding($.NSUTF8StringEncoding));
}

function put(line) {
	words = $.NSData.alloc.initWithBase64EncodedStringOptions(line, 0);
	const item = $.NSPasteboardItem.alloc.init;
	item.setDataProviderForTypes(keeper, $([TEXT]));
	item.setStringForType("", PASSING);
	board.prepareForNewContentsWithOptions(ONLY_HERE);
	board.writeObjects($([item]));
	mine = Number(board.changeCount);
	say("ready");
}

function giveBack() {
	// Somebody may have copied something else in the meantime.
	if (mine !== Number(board.changeCount)) {
		return;
	}

	board.clearContents;

	if (before.length > 0) {
		board.writeObjects($(before));
	}
}

ObjC.registerSubclass({
	name: "ClipboardKeeper",
	protocols: ["NSPasteboardItemDataProvider"],
	methods: {
		"pasteboard:item:provideDataForType:": {
			types: ["void", ["id", "id", "id"]],
			implementation(_board, item, type) {
				item.setDataForType(words, type);
				say("taken");
			},
		},
		"heard:": {
			types: ["void", ["id"]],
			implementation(notification) {
				const data = notification.userInfo.objectForKey(
					$.NSFileHandleNotificationDataItem,
				);

				if (Number(data.length) === 0) {
					giveBack();
					$.exit(0);
				}

				heard += $.NSString.alloc.initWithDataEncoding(
					data,
					$.NSUTF8StringEncoding,
				).js;
				const lines = heard.split("\n");
				heard = lines.pop();
				lines.forEach(put);
				input.readInBackgroundAndNotify;
			},
		},
	},
});

const keeper = $.ClipboardKeeper.alloc.init;
$.NSNotificationCenter.defaultCenter.addObserverSelectorNameObject(
	keeper,
	"heard:",
	$.NSFileHandleReadCompletionNotification,
	input,
);
input.readInBackgroundAndNotify;
$.NSRunLoop.currentRunLoop.run;
