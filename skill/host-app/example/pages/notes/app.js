// Notes, each a doc. The list is the view "/", and a note is "/note/<id>".

// How long to wait after the last key before a note is saved, in milliseconds.
const WAIT = 600;

const byId = ( id ) => document.getElementById( id );
const titleField = byId( "note-title" );
const textField = byId( "note-text" );

// Any page or lambda can write a doc, so a field can be missing.
const titleOf = ( note ) => String( note.data.title ?? "" );
const textOf = ( note ) => String( note.data.text ?? "" );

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

// Only the newest view is drawn, also when an older one takes longer to read.
let shown = 0;

async function show() {
	const mine = ++shown;
	const id = host.view.match( /^\/note\/([^/]+)$/ )?.[ 1 ];
	try {
		if ( id ) await showNote( id , () => mine === shown );
		else await showList( () => mine === shown );
	} catch {
		if ( mine === shown ) tell( "message.not_read" , show );
		return;
	}
	if ( mine !== shown ) return;
	byId( "list" ).hidden = Boolean( id );
	byId( "note" ).hidden = !id;
}

async function go( view , options ) {
	await host.go( view , options );
	await show();
}

// The list

async function showList( isNewest ) {
	const notes = await host.docs.list( "notes" , { fields: [ "title" ] } );
	if ( !isNewest() ) return;
	notes.sort( ( a , b ) => titleOf( a ).localeCompare( titleOf( b ) ) || ( a.id < b.id ? -1 : 1 ) );
	const rows = notes.map( ( note ) => {
		const row = byId( "row" ).content.firstElementChild.cloneNode( true );
		row.textContent = titleOf( note ).trim() || host.text( "list.untitled" );
		row.addEventListener( "click" , () => go( `/note/${note.id}` ) );
		return row;
	} );
	byId( "list-notes" ).replaceChildren( ...rows );
	byId( "list-notes" ).hidden = rows.length === 0;
	byId( "list-empty" ).hidden = rows.length > 0;
	byId( "list-counted" ).textContent = "";
}

byId( "list-add" ).addEventListener( "click" , async () => {
	try {
		const { id } = await host.docs.create( "notes" , { title: "" , text: "" } );
		await go( `/note/${id}` );
		titleField.focus();
	} catch {
		tell( "message.not_saved" );
	}
} );

byId( "list-count" ).addEventListener( "click" , async ( { currentTarget: button } ) => {
	button.disabled = true;
	try {
		// The lambda can open only the docs that are named here.
		const counted = await host.call( "lambdas/count-words" , {} , { docs: [ { collection: "notes" } ] } );
		byId( "list-counted" ).textContent = host.text( "list.counted" , counted );
	} catch {
		tell( "message.not_counted" );
	}
	button.disabled = false;
} );

// One note

// The ID of the note in the fields, and what of it is not saved yet.
let open = null;
let changes = {};
let timer = null;
let saving = Promise.resolve();

async function showNote( id , isNewest ) {
	await save();
	const { items: [ note ] } = await host.docs.get( "notes" , [ id ] );
	if ( !isNewest() ) return;
	open = note ? id : null;
	byId( "note-fields" ).hidden = !note;
	byId( "note-missing" ).hidden = Boolean( note );
	if ( !note ) return;
	titleField.value = titleOf( note );
	textField.value = textOf( note );
}

function change( name , value ) {
	changes[ name ] = value;
	clearTimeout( timer );
	timer = setTimeout( save , WAIT );
}

// save writes what changed, one change after the other. What could not be saved goes along with
// the next change.
function save() {
	clearTimeout( timer );
	const id = open;
	saving = saving.then( async () => {
		const fields = changes;
		if ( Object.keys( fields ).length === 0 ) return;
		changes = {};
		try {
			await host.docs.set( "notes" , id , fields );
			hideMessage();
		} catch {
			if ( id === open ) changes = { ...fields , ...changes };
			tell( "message.not_saved" , save );
		}
	} );
	return saving;
}

titleField.addEventListener( "input" , () => change( "title" , titleField.value ) );
textField.addEventListener( "input" , () => change( "text" , textField.value ) );
// The page can be closed at any time.
document.addEventListener( "visibilitychange" , () => { if ( document.hidden ) save(); } );

byId( "note-back" ).addEventListener( "click" , async () => {
	await save();
	await go( "/" , { back: true } );
} );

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
} );

await host.ready;
host.on( "view" , show );
await show();
