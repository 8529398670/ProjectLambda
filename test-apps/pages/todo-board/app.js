// One board with three lists. The board and each card are docs, and every change
// is written straight to them. Only sorting a list is left to a lambda.

const BOARD = "main";

// Between two cards there is room for many moves before their numbers are too
// close to put another one in the middle.
const STEP = 1024;
const CLOSEST = 0.000001;

// The most changes in one batch.
const BATCH = 500;

const byId = ( id ) => document.getElementById( id );
const panel = byId( "panel" );
const titleField = byId( "panel-title" );
const noteField = byId( "panel-note" );

// The cards by ID, each with what its doc holds.
let cards = new Map();
// The lists in order, each with its elements.
let lists = [];
// The element of each card, which stays the same so that it keeps the focus.
const faces = new Map();
// The ID of the card in the panel, or null.
let open = null;
// The IDs of the cards that a search found, or null without one.
let found = null;

// Texts of a doc can be missing, because any page or lambda can write one.
const titleOf = ( card ) => String( card.title ?? "" );
const noteOf = ( card ) => String( card.note ?? "" );
const orderOf = ( card ) => Number( card.order ) || 0;

// The lambda has the same rule for two cards with one number.
function cardsIn( list ) {
	return [ ...cards ]
		.map( ( [ id , card ] ) => ( { id , card } ) )
		.filter( ( one ) => one.card.list === list )
		.sort( ( a , b ) => orderOf( a.card ) - orderOf( b.card ) || ( a.id < b.id ? -1 : 1 ) );
}

// Reading and saving

let saving = 0;
let dragging = false;
let reading = false;
// Whether the docs have to be read again.
let stale = false;
// How many changes were made here, and how many times saving one failed.
let changes = 0;
let failures = 0;
let queue = Promise.resolve();

const isBusy = () => saving > 0 || dragging;

// refresh reads the cards again. If something changes here in the meantime, what
// it read is old, and it reads once more when that is over.
async function refresh() {
	stale = true;
	if ( reading ) return;
	reading = true;
	try {
		while ( stale && !isBusy() ) {
			stale = false;
			const before = changes;
			const docs = await host.docs.list( "cards" );
			if ( isBusy() || changes !== before ) {
				stale = true;
				continue;
			}
			takeCards( docs );
			if ( told === "message.not_read" ) hideMessage();
			if ( told === "message.not_saved_or_read" ) tell( "message.not_saved" );
		}
	} catch {
		// The next change that is saved reads them.
		stale = true;
		const both = told === "message.not_saved" || told === "message.not_saved_or_read";
		tell( both ? "message.not_saved_or_read" : "message.not_read" , start );
	} finally {
		reading = false;
	}
}

function takeCards( docs ) {
	cards = new Map( docs.map( ( doc ) => [ doc.id , doc.data ] ) );
	// One in a list that is not there would be lost from sight.
	for ( const card of cards.values() ) {
		if ( !lists.some( ( list ) => list.id === card.list ) ) card.list = lists[ 0 ].id;
	}
	draw();
	if ( searchField.value ) search();
}

// save writes a change that the board shows already. The changes go one after the
// other, so that a card is there before it is changed. After one that failed,
// those waiting behind it are dropped too, because they may build on it.
function save( write , failed = "message.not_saved" ) {
	saving++;
	changes++;
	const before = failures;
	queue = queue.then( async () => {
		try {
			if ( failures === before ) await write();
		} catch {
			failures++;
			stale = true;
			tell( failed );
		}
		saving--;
		if ( stale ) refresh();
		else if ( saving === 0 && searchField.value ) search();
	} );
	draw();
}

function change( id , fields ) {
	Object.assign( cards.get( id ) , fields );
	save( () => host.docs.set( "cards" , id , fields ) );
}

function add( list , title ) {
	// It may not have the words that are searched for, and would not be seen.
	emptySearch();
	// An ID of its own lets the card be used before the host has answered.
	const id = Array.from( crypto.getRandomValues( new Uint8Array( 12 ) ) , ( byte ) => byte.toString( 16 ).padStart( 2 , "0" ) ).join( "" );
	const last = cardsIn( list ).at( -1 );
	const card = { title , note: "" , list , order: last ? orderOf( last.card ) + STEP : STEP , done: false };
	cards.set( id , card );
	const data = { ...card };
	save( () => host.docs.create( "cards" , data , { id } ) );
}

function remove( id ) {
	cards.delete( id );
	save( () => host.docs.delete( "cards" , id ) );
}

// move puts a card at a place in a list, counted without the card itself.
function move( id , list , place ) {
	const others = cardsIn( list ).filter( ( one ) => one.id !== id );
	const before = others[ place - 1 ];
	const after = others[ place ];
	if ( before && after && orderOf( after.card ) - orderOf( before.card ) < CLOSEST ) {
		others.splice( place , 0 , { id , card: cards.get( id ) } );
		return renumber( list , others );
	}
	let order = STEP;
	if ( before && after ) order = ( orderOf( before.card ) + orderOf( after.card ) ) / 2;
	else if ( before ) order = orderOf( before.card ) + STEP;
	else if ( after ) order = orderOf( after.card ) - STEP;
	change( id , { list , order } );
}

function renumber( list , all ) {
	const writes = all.map( ( { id , card } , index ) => {
		const fields = { list , order: ( index + 1 ) * STEP };
		Object.assign( card , fields );
		return { verb: "docs.set" , input: { collection: "cards" , id , fields } };
	} );
	save( async () => {
		for ( let at = 0; at < writes.length; at += BATCH ) await host.docs.batch( writes.slice( at , at + BATCH ) );
	} );
}

function sort( list , by ) {
	save( async () => {
		const docs = [ { collection: "cards" , where: { field: "list" , op: "is" , value: list } , change: true } ];
		await host.call( "lambdas/sort-list" , { list , by } , { docs } );
		stale = true;
	} , "message.not_sorted" );
}

// Search

const searchField = byId( "search-field" );
let searches = 0;

// search asks the host which cards have the words, so that case and accents count here
// as they do everywhere else. Only the answer to the newest question is shown.
async function search() {
	const mine = ++searches;
	const text = searchField.value.trim();
	const ids = new Set();
	setDragging();
	try {
		let cursor;
		while ( text ) {
			const part = await host.docs.query( "cards" , { search: { text , fields: [ "title" , "note" ] } , fields: [] , limit: 500 , cursor } );
			if ( mine !== searches ) return;
			for ( const { id } of part.items ) ids.add( id );
			cursor = part.next;
			if ( !cursor ) break;
		}
	} catch {
		if ( mine === searches ) tell( "message.not_searched" , search );
		showHandles();
		return;
	}
	if ( told === "message.not_searched" ) hideMessage();
	found = text ? ids : null;
	draw();
	if ( found ) showFound();
}

// A card can be dragged only while all of them are there, or it would land between two
// that are not next to each other.
function setDragging() {
	const isSearching = searchField.value.trim() !== "";
	for ( const { sortable } of lists ) sortable.option( "disabled" , isSearching );
}

// showHandles takes the handles away during a search. It is not part of setDragging,
// because with many cards it takes long enough to hold up the question to the host.
function showHandles() {
	document.body.classList.toggle( "is-searching" , searchField.value.trim() !== "" );
}

// showFound goes to the first list with a card in it, if a phone shows one without any.
function showFound() {
	const left = byId( "lists" ).getBoundingClientRect().left;
	const away = ( { section } ) => Math.abs( section.getBoundingClientRect().left - left );
	const nearest = lists.reduce( ( one , other ) => away( other ) < away( one ) ? other : one );
	const first = lists.find( ( { box } ) => box.children.length > 0 );
	if ( first && nearest.box.children.length === 0 ) first.section.scrollIntoView( { block: "nearest" , inline: "nearest" } );
}

function emptySearch() {
	if ( !searchField.value ) return;
	searchField.value = "";
	search();
}

searchField.addEventListener( "input" , search );
searchField.addEventListener( "keydown" , ( event ) => { if ( event.key === "Escape" ) emptySearch(); } );
byId( "search" ).addEventListener( "submit" , ( event ) => event.preventDefault() );
byId( "search-empty" ).addEventListener( "click" , () => {
	emptySearch();
	searchField.focus();
} );

// Message

let again = null;
// The name of the text that is shown, or null.
let told = null;

// tell shows what went wrong. With a function, it also has a button to try again.
function tell( text , retry = null ) {
	told = text;
	again = retry;
	byId( "message-text" ).textContent = host.text( text );
	byId( "message-again" ).hidden = !retry;
	byId( "message" ).hidden = false;
	placeMessage();
}

function hideMessage() {
	told = null;
	byId( "message" ).hidden = true;
}

// Nothing outside of an open panel can be pressed.
function placeMessage() {
	const place = panel.open ? panel : document.body;
	if ( byId( "message" ).parentElement !== place ) place.prepend( byId( "message" ) );
}

byId( "message-close" ).addEventListener( "click" , hideMessage );
byId( "message-again" ).addEventListener( "click" , () => {
	hideMessage();
	again?.();
} );

// Board

function makeList( id , name ) {
	const section = byId( "list-template" ).content.cloneNode( true ).firstElementChild;
	const find = ( selector ) => section.querySelector( selector );
	section.dataset.list = id;
	find( ".list-name" ).textContent = name;

	const menu = find( ".list-sort" );
	find( "summary" ).setAttribute( "aria-label" , host.text( "list.sort" , { name } ) );
	for ( const button of menu.querySelectorAll( "[data-by]" ) ) {
		button.addEventListener( "click" , () => {
			menu.open = false;
			sort( id , button.dataset.by );
		} );
	}

	const field = find( ".list-add input" );
	field.placeholder = host.text( "list.add" );
	field.setAttribute( "aria-label" , host.text( "list.add_to" , { name } ) );
	const box = find( ".list-cards" );
	find( ".list-add" ).addEventListener( "submit" , ( event ) => {
		event.preventDefault();
		const title = field.value.trim();
		field.value = "";
		// The field keeps the focus, for the next card.
		field.focus();
		if ( !title ) return;
		add( id , title );
		box.scrollTop = box.scrollHeight;
	} );

	box.dataset.list = id;
	const sortable = Sortable.create( box , {
		group: "cards",
		handle: ".face-handle",
		draggable: ".face",
		ghostClass: "is-place",
		animation: 150,
		// Its own drawing of the drag works by touch too.
		forceFallback: true,
		fallbackOnBody: true,
		fallbackTolerance: 3,
		// Holding a card at the edge goes on to the next list.
		scrollSensitivity: 60,
		onStart() {
			dragging = true;
			document.body.classList.add( "is-dragging" );
		},
		onEnd( { item , from , to , oldIndex , newIndex } ) {
			dragging = false;
			document.body.classList.remove( "is-dragging" );
			const moved = from !== to || oldIndex !== newIndex;
			if ( moved ) move( item.dataset.card , to.dataset.list , [ ...to.children ].indexOf( item ) );
			else if ( stale ) refresh();
		},
	} );
	return { id , name , section , box , sortable , count: find( ".list-count" ) };
}

function makeFace( id ) {
	const face = byId( "card-template" ).content.cloneNode( true ).firstElementChild;
	face.dataset.card = id;
	face.querySelector( ".face-tick" ).addEventListener( "click" , () => change( id , { done: !cards.get( id ).done } ) );
	face.querySelector( ".face-title" ).addEventListener( "click" , () => go( `/card/${id}` ) );
	return face;
}

function drawFace( id , card ) {
	if ( !faces.has( id ) ) faces.set( id , makeFace( id ) );
	const face = faces.get( id );
	const done = Boolean( card.done );
	const title = titleOf( card );
	face.classList.toggle( "is-done" , done );
	face.querySelector( ".face-title" ).textContent = title;
	face.querySelector( ".face-handle" ).title = host.text( "card.drag" , { title } );
	const tick = face.querySelector( ".face-tick" );
	tick.setAttribute( "aria-pressed" , String( done ) );
	tick.setAttribute( "aria-label" , host.text( "card.tick" , { title } ) );
	tick.firstElementChild.className = done ? "bi bi-check-circle-fill" : "bi bi-circle";
	return face;
}

function draw() {
	const shows = ( { id } ) => !found || found.has( id );
	let count = 0;
	for ( const list of lists ) {
		const wanted = cardsIn( list.id ).filter( shows ).map( ( { id , card } ) => drawFace( id , card ) );
		count += wanted.length;
		list.count.textContent = wanted.length;
		const there = list.box.children;
		// Putting an element in again takes the focus from it.
		const same = there.length === wanted.length && wanted.every( ( face , index ) => face === there[ index ] );
		if ( !same ) list.box.replaceChildren( ...wanted );
	}
	setDragging();
	showHandles();
	byId( "search-empty" ).hidden = found === null;
	const says = found ? host.text( "search.found" , { count } ) : "";
	if ( byId( "search-found" ).textContent !== says ) byId( "search-found" ).textContent = says;
	for ( const id of faces.keys() ) if ( !cards.has( id ) ) faces.delete( id );
	if ( open !== null ) fillPanel();
}

// An open menu closes when something else is pressed.
document.addEventListener( "click" , ( event ) => {
	for ( const menu of document.querySelectorAll( ".list-sort[open]" ) ) {
		if ( !menu.contains( event.target ) ) menu.open = false;
	}
} );

// Panel

// What each field showed before anyone typed in it. Only what a person changed is
// saved, so a field that was just looked at never undoes a change made elsewhere.
const shown = new Map();

function fillPanel() {
	const card = cards.get( open );
	byId( "panel-card" ).hidden = !card;
	byId( "panel-missing" ).hidden = Boolean( card );
	if ( !card ) return;
	for ( const [ field , value ] of [ [ titleField , titleOf( card ) ] , [ noteField , noteOf( card ) ] ] ) {
		if ( field === document.activeElement && field.value !== shown.get( field ) ) continue;
		if ( field.value !== value ) field.value = value;
		// A field can change the text it is given, such as its line ends.
		shown.set( field , field.value );
	}
	byId( "panel-list" ).value = card.list;
	byId( "panel-done" ).checked = Boolean( card.done );
}

function saveFields() {
	if ( !cards.has( open ) ) return;
	const fields = {};
	// Pasted text can have more than one line.
	const title = titleField.value.trim().replace( /\s*\n\s*/g , " " );
	if ( titleField.value !== shown.get( titleField ) && title ) fields.title = title;
	if ( noteField.value !== shown.get( noteField ) ) fields.note = noteField.value;
	// A card without a title could not be opened again.
	if ( !title ) titleField.value = shown.get( titleField );
	if ( Object.keys( fields ).length === 0 ) return;
	shown.set( titleField , titleField.value );
	shown.set( noteField , noteField.value );
	change( open , fields );
}

function askBeforeDeleting( asking ) {
	byId( "panel-delete" ).hidden = asking;
	byId( "panel-sure" ).hidden = !asking;
	if ( asking ) byId( "panel-delete-no" ).focus();
}

function showView( view ) {
	saveFields();
	const id = view.match( /^\/card\/([^/]+)$/ )?.[ 1 ] ?? null;
	if ( id === open ) return;
	open = id;
	if ( id === null ) {
		panel.close();
	} else {
		shown.clear();
		// Nothing of the card before may count as typed for this one.
		document.activeElement?.blur();
		fillPanel();
		askBeforeDeleting( false );
		if ( !panel.open ) panel.showModal();
	}
	placeMessage();
}

// go shows a view and puts it in the address.
function go( view , options ) {
	showView( view );
	// Without it only the address is wrong.
	host.go( view , options ).catch( () => {} );
}

// Escape and the buttons close the panel, and then the address has to follow. Back
// changed it already.
const closePanel = () => { if ( open !== null ) go( "/" , { back: true } ); };
panel.addEventListener( "close" , closePanel );
byId( "panel-close" ).addEventListener( "click" , closePanel );
byId( "panel-to-board" ).addEventListener( "click" , closePanel );
// Next to the panel.
panel.addEventListener( "pointerdown" , ( event ) => {
	const { left , right , top , bottom } = panel.getBoundingClientRect();
	const inside = event.clientX >= left && event.clientX <= right && event.clientY >= top && event.clientY <= bottom;
	if ( event.target === panel && !inside ) closePanel();
} );

titleField.addEventListener( "change" , saveFields );
noteField.addEventListener( "change" , saveFields );
titleField.addEventListener( "keydown" , ( event ) => {
	// Enter also ends a word that an input method is still putting together.
	if ( event.key !== "Enter" || event.isComposing ) return;
	event.preventDefault();
	closePanel();
} );
byId( "panel-done" ).addEventListener( "change" , ( event ) => change( open , { done: event.target.checked } ) );
byId( "panel-list" ).addEventListener( "change" , ( event ) => move( open , event.target.value , cardsIn( event.target.value ).length ) );
byId( "panel-delete" ).addEventListener( "click" , () => askBeforeDeleting( true ) );
byId( "panel-delete-no" ).addEventListener( "click" , () => {
	askBeforeDeleting( false );
	byId( "panel-delete" ).focus();
} );
byId( "panel-delete-yes" ).addEventListener( "click" , () => {
	const id = open;
	closePanel();
	remove( id );
} );

// Start

// getBoard gives the board, and makes it at the first visit.
async function getBoard() {
	const get = async () => ( await host.docs.get( "boards" , BOARD ) ).data;
	try {
		return await get();
	} catch ( error ) {
		if ( error.code !== "not_found" ) throw error;
	}
	const names = [ "todo" , "doing" , "done" ];
	const board = {
		lists: Object.fromEntries( names.map( ( id , index ) => [ id , { name: host.text( `board.${id}` ) , order: ( index + 1 ) * STEP } ] ) ),
	};
	try {
		await host.docs.create( "boards" , board , { id: BOARD } );
		return board;
	} catch ( error ) {
		// Another tab was faster.
		if ( error.code !== "id_taken" ) throw error;
		return get();
	}
}

function drawBoard( board ) {
	lists = Object.entries( board.lists )
		.sort( ( [ , a ] , [ , b ] ) => a.order - b.order )
		.map( ( [ id , { name } ] ) => makeList( id , name ) );
	byId( "lists" ).replaceChildren( ...lists.map( ( list ) => list.section ) );
	byId( "panel-list" ).replaceChildren( ...lists.map( ( { id , name } ) => new Option( name , id ) ) );
}

// start also runs again after it failed.
async function start() {
	if ( lists.length > 0 ) return refresh();
	try {
		const [ board , docs ] = await Promise.all( [ getBoard() , host.docs.list( "cards" ) ] );
		// A second start was faster.
		if ( lists.length > 0 ) return;
		drawBoard( board );
		takeCards( docs );
		showView( host.view );
		document.documentElement.dataset.started = "yes";
	} catch {
		tell( "message.not_read" , start );
	}
}

await host.ready;
byId( "message-close" ).setAttribute( "aria-label" , host.text( "message.close" ) );
byId( "panel-close" ).setAttribute( "aria-label" , host.text( "panel.close" ) );
searchField.placeholder = host.text( "search.field" );
searchField.setAttribute( "aria-label" , host.text( "search.field" ) );
byId( "search-empty" ).setAttribute( "aria-label" , host.text( "search.empty" ) );
host.on( "view" , ( view ) => { if ( lists.length > 0 ) showView( view ); } );
// The host does not tell a page yet when a doc changes.
document.addEventListener( "visibilitychange" , () => { if ( !document.hidden ) start(); } );
await start();
