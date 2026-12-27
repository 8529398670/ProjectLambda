// Notes, each a doc. The list is the view "/", and a note is "/note/<id>".

// How long to wait after the last key before a note is saved, in milliseconds.
const WAIT = 600;

const byId = ( id ) => document.getElementById( id );
const titleField = byId( "note-title" );
const textField = byId( "note-text" );
const FIELDS = [ [ titleField , "title" ] , [ textField , "text" ] ];

// Any page or lambda can write a doc, so a field can be missing.
const titleOf = ( note ) => String( note.data.title ?? "" );
const textOf = ( note ) => String( note.data.text ?? "" );
const READ = { title: titleOf , text: textOf };

// Somebody with a link, or who never changes anything, only reads. For the rest, a note that
// is not shared has no can, and a shared one says what this person may do.
const isHard = () => Boolean( host.link ) || [ "viewer" , "visitor" ].includes( host.me.role );
const mayChange = ( note ) => !isHard() && [ undefined , "change" ].includes( note.can );

// Messages

let again = null;

// tell shows what went wrong, with a button if there is something to do again.
function tell( name , work = null ) {
	again = work;
	byId( "message-text" ).textContent = host.text( name );
	byId( "message-again" ).hidden = !work;
	byId( "message" ).hidden = false;
}

function hideMessage() {
	byId( "message" ).hidden = true;
}

byId( "message-again" ).addEventListener( "click" , () => { hideMessage(); again(); } );

// Views

// Only the newest view is drawn, also when an older one takes longer to start.
let shown = 0;

// Ends what the view before this one watched.
let stopWatching = () => {};

async function show() {
	const mine = ++shown;
	const id = host.view.match( /^\/note\/([^/]+)$/ )?.[ 1 ];
	stopWatching();
	stopWatching = () => {};
	byId( "list" ).hidden = Boolean( id );
	byId( "note" ).hidden = !id;
	if ( id ) await showNote( id , () => mine === shown );
	else showList();
}

async function go( view , options ) {
	await host.go( view , options );
	await show();
}

// The list

// The rows by the ID of their note, so that a row that stays is changed and not made again.
let rows = new Map();

// watch gives the notes now, and again each time that anybody changed one.
function showList() {
	byId( "list-add" ).hidden = isHard();
	byId( "list-count" ).hidden = Boolean( host.link );
	stopWatching = host.docs.watch( "notes" , { limit: 500 } , ( { items } ) => drawList( items ) );
}

function rowOf( note ) {
	const row = rows.get( note.id ) ?? byId( "row" ).content.firstElementChild.cloneNode( true );
	if ( !rows.has( note.id ) ) row.addEventListener( "click" , () => go( `/note/${note.id}` ) );
	row.querySelector( ".row-title" ).textContent = titleOf( note ).trim() || host.text( "list.untitled" );
	// A note of somebody else, which was shared with this person.
	const mark = row.querySelector( ".row-mark" );
	mark.hidden = [ undefined , host.me.id ].includes( note.owner );
	mark.setAttribute( "aria-label" , host.text( "list.shared" ) );
	return row;
}

function drawList( notes ) {
	notes.sort( ( a , b ) => titleOf( a ).localeCompare( titleOf( b ) ) || ( a.id < b.id ? -1 : 1 ) );
	const list = notes.map( rowOf );
	rows = new Map( notes.map( ( { id } , at ) => [ id , list[ at ] ] ) );
	const parent = byId( "list-notes" );
	if ( list.some( ( row , at ) => parent.children[ at ] !== row ) || parent.children.length !== list.length ) parent.replaceChildren( ...list );
	parent.hidden = list.length === 0;
	byId( "list-empty" ).hidden = list.length > 0;
}

byId( "list-add" ).addEventListener( "click" , async () => {
	try {
		const { id } = await host.docs.create( "notes" , { title: "" , text: "" } );
		await go( `/note/${id}` );
		titleField.focus();
	} catch {
		tell( "message.not_saved" );
	}
});

// Counting is a lambda, which only the host can run, so it waits for a connection.
let isCounting = false;
const drawOnline = () => {
	byId( "list-count" ).disabled = isCounting || !host.isOnline;
	byId( "list-offline" ).hidden = host.isOnline;
};

byId( "list-count" ).addEventListener( "click" , async () => {
	isCounting = true;
	drawOnline();
	try {
		// The lambda can open only the docs that are named here.
		const counted = await host.call( "lambdas/count-words" , {} , { docs: [ { collection: "notes" } ] } );
		byId( "list-counted" ).textContent = host.text( "list.counted" , counted );
	} catch {
		tell( "message.not_counted" );
	}
	isCounting = false;
	drawOnline();
});

// One note

// The ID of the note in the fields, and what of it is not saved yet, or is being saved.
let open = null;
let changes = {};
let sending = {};
// What the host had when that was typed, and the revision that it was in.
let before = {};
let revision = 0;
let timer = null;
let saving = Promise.resolve();

async function showNote( id , isNewest ) {
	await save();
	if ( !isNewest() ) return;
	// What could not be saved belongs to the note before.
	if ( open !== id ) changes = {};
	tellUnsaved();
	open = id;
	byId( "note-fields" ).hidden = true;
	byId( "note-missing" ).hidden = true;
	stopWatching = host.docs.watch( "notes" , id , ( note ) => drawNote( id , note ) );
}

// setValue puts a text into a field and keeps the cursor by the same words, also where the text
// changed before it.
function setValue( field , value ) {
	const old = field.value;
	if ( old === value ) return;
	const [ start , end ] = [ field.selectionStart , field.selectionEnd ];
	let before = 0;
	while ( before < old.length && old[ before ] === value[ before ] ) before++;
	let after = 0;
	while ( after < old.length - before && old.at( -1 - after ) === value.at( -1 - after ) ) after++;
	const moved = ( at ) => at <= before ? at : at >= old.length - after ? at + value.length - old.length : before;
	field.value = value;
	if ( document.activeElement === field ) field.setSelectionRange( moved( start ) , moved( end ) );
}

// drawNote shows a note as it is now, or that it is not there, such as when it is not shared any
// more. What somebody else wrote is put into a text that is typed here and not saved yet.
function drawNote( id , note ) {
	open = note ? id : null;
	byId( "note-fields" ).hidden = !note;
	byId( "note-missing" ).hidden = Boolean( note );
	for ( const piece of [ byId( "note-share" ) , byId( "note-here" ) ] ) {
		if ( note && piece.getAttribute( "doc" ) !== id ) piece.setAttribute( "doc" , id );
		if ( !note ) piece.removeAttribute( "doc" );
	}
	if ( !note ) {
		clearTimeout( timer );
		changes = {};
		tellUnsaved();
		return;
	}
	const may = mayChange( note );
	// Nothing can be saved without the right to, so what was typed is not kept.
	if ( !may ) {
		clearTimeout( timer );
		changes = {};
		tellUnsaved();
	}
	revision = note.revision;
	for ( const [ field , name ] of FIELDS ) {
		field.readOnly = !may;
		const theirs = READ[ name ]( note );
		if ( !( name in changes ) && !( name in sending ) ) setValue( field , theirs );
		// What is on its way comes back too, and is no text of somebody else.
		else if ( theirs !== before[ name ] && theirs !== sending[ name ] ) {
			setValue( field , host.mergeText( before[ name ] , field.value , theirs ) );
			change( name , field.value );
		}
		before[ name ] = theirs;
	}
	byId( "note-delete" ).hidden = !may;
	byId( "note-read-only" ).hidden = may;
}

function change( name , value ) {
	changes[ name ] = value;
	tellUnsaved();
	clearTimeout( timer );
	timer = setTimeout( save , WAIT );
}

// tellUnsaved lets the host know whether something is only in this page, so that it asks before the
// tab is closed.
const tellUnsaved = () => host.unsaved( Object.keys( { ...changes , ...sending } ).length > 0 );

// save writes what changed, one change after the other. What could not be saved goes along with
// the next change.
function save() {
	clearTimeout( timer );
	const id = open;
	saving = saving.then( async () => {
		// Somebody who writes in the same note can be faster a few times.
		for ( let left = 5; left > 0 && Object.keys( changes ).length > 0; left-- ) {
			const fields = changes;
			changes = {};
			sending = fields;
			let isBehind = false;
			try {
				const saved = await host.docs.set( "notes" , id , fields , host.isOnline ? { base_revision: revision } : {} );
				if ( id === open ) {
					Object.assign( before , fields );
					revision = saved.revision ?? revision;
				}
				hideMessage();
			} catch ( error ) {
				if ( id === open ) changes = { ...fields , ...changes };
				isBehind = error.code === "changed" && left > 1;
				if ( !isBehind ) tell( "message.not_saved" , save );
			}
			sending = {};
			if ( !isBehind ) break;
			const { items: [ note ] } = await host.docs.get( "notes" , [ id ] ).catch( () => ( { items: [] } ) );
			if ( note && id === open ) drawNote( id , note );
		}
		tellUnsaved();
	});
	return saving;
}

titleField.addEventListener( "input" , () => change( "title" , titleField.value ) );
textField.addEventListener( "input" , () => change( "text" , textField.value ) );
// The page can be closed at any time.
document.addEventListener( "visibilitychange" , () => { if ( document.hidden ) save(); } );

byId( "note-back" ).addEventListener( "click" , async () => {
	await save();
	await go( "/" , { back: true } );
});

byId( "note-delete" ).addEventListener( "click" , async () => {
	const texts = { yes: host.text( "note.delete_yes" ) , no: host.text( "note.delete_no" ) };
	if ( !await host.ask( host.text( "note.delete_question" ) , texts ) ) return;
	await save();
	try {
		await host.docs.delete( "notes" , open );
		await go( "/" , { back: true } );
	} catch {
		tell( "message.not_saved" );
	}
});

await host.ready;
host.on( "view" , show );
// The person goes somewhere else, and the host waits a moment for this.
host.on( "leave" , save );
host.onOnline( drawOnline );
drawOnline();
await show();
