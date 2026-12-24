// Reads keys the same way in the shell and in a page. lib/host.js has this in it.
//
// Keys are written as Mod+Shift+k, with the name that the browser gives the last one. Mod is Cmd
// on a Mac and Ctrl elsewhere, and Ctrl is only the Mac's own.
const Strokes = {
	isMac: /Mac|iPhone|iPad/.test( navigator.platform || navigator.userAgent ),

	HELD: [ "Mod" , "Ctrl" , "Alt" , "Shift" ],

	// pressed gives the keys of an event, or nothing for one that is only held.
	pressed( event ) {
		let { key } = event;
		if ( !key || event.isComposing || [ "Shift" , "Control" , "Alt" , "AltGraph" , "Meta" , "CapsLock" , "Dead" , "Process" , "Unidentified" ].includes( key ) ) return "";
		// Alt and a letter give another sign on a Mac, but that letter is meant.
		const letter = event.altKey && /^(?:Key|Digit)(.)$/.exec( event.code );
		if ( letter ) [ , key ] = letter;
		if ( !this.isMac && event.metaKey ) return "";
		const held = [ this.isMac ? event.metaKey : event.ctrlKey , this.isMac && event.ctrlKey , event.altKey , event.shiftKey ];
		return this.write( this.HELD.filter( ( name , at ) => held[ at ] ) , key );
	},

	// clean gives keys as `pressed` would, or nothing if they are not written right.
	clean( text ) {
		const parts = String( text ).split( /\+(?=.)/ );
		const key = parts.pop();
		if ( !key || parts.some( ( part ) => !this.HELD.includes( part ) ) || this.HELD.includes( key ) || key.length > 1 && !/^[A-Z][A-Za-z0-9]+$/.test( key ) ) return "";
		const keys = this.write( this.isMac ? parts : parts.map( ( part ) => part === "Ctrl" ? "Mod" : part ) , key );
		// Without them, nobody could use a page with the keys.
		return /^(?:Shift\+)?(?:Tab|Enter|Space)$/.test( keys ) ? "" : keys;
	},

	write( held , key ) {
		if ( key === " " ) key = "Space";
		const isSign = key.length === 1 && key.toLowerCase() === key.toUpperCase();
		if ( key.length === 1 ) key = key.toLowerCase();
		// Some keyboards need Shift for a sign, and others do not.
		return [ ...this.HELD.filter( ( name ) => held.includes( name ) && !( isSign && name === "Shift" ) ) , key ].join( "+" );
	},

	// In a field these are about what was typed there.
	OF_FIELDS: [ "Mod+z" , "Mod+Shift+z" , "Mod+y" ],

	// counts says whether keys are for a shortcut where they were pressed. In a field, most of
	// them are what someone types.
	counts( keys , target ) {
		const isField = target?.isContentEditable || target?.matches?.( "textarea, select, input:not([type=checkbox], [type=radio], [type=button], [type=submit], [type=range], [type=color], [type=file])" );
		return !isField || keys.startsWith( "Mod+" ) && !this.OF_FIELDS.includes( keys ) || keys === "Escape";
	},

	// caps gives what is written on each key of this device.
	caps( keys ) {
		const held = this.isMac ? { Mod: "⌘" , Ctrl: "⌃" , Alt: "⌥" , Shift: "⇧" } : { Mod: "Ctrl" , Alt: "Alt" , Shift: "Shift" };
		const names = { Escape: "Esc" , ArrowUp: "↑" , ArrowDown: "↓" , ArrowLeft: "←" , ArrowRight: "→" };
		const parts = keys.split( /\+(?=.)/ );
		const key = parts.pop();
		return [ ...parts.map( ( part ) => held[ part ] ) , names[ key ] ?? ( key.length === 1 ? key.toUpperCase() : key ) ];
	},
};
