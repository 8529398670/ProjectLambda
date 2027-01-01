// Lines below the bar about the person themselves: who made a sign-in link for them, where their time
// is over soon, and an owner whose key is another one than their browser knows. js/notes_bar.js and
// js/asking.js put lines there too.
const Notices = {
	// What was closed here. It is back after the next load, if it still holds.
	closed: new Set(),
	lines: new Map(),

	// put shows a line with a button. With `close` it has a second one, to put it off for good.
	put( name , text , label , work , close ) {
		if ( !text || this.closed.has( name ) ) this.lines.delete( name ); else this.lines.set( name , { text , label , work , close } );
		this.draw();
	},

	draw() {
		const box = document.getElementById( "notices" );
		// A line that stays keeps its button, which someone may be about to press.
		const now = [ ...this.lines ].map( ( [ name , { text } ] ) => `${name} ${text}` ).join( "\n" );
		if ( box.dataset.now === now ) return;
		box.dataset.now = now;
		box.hidden = this.lines.size === 0;
		box.replaceChildren( ...[ ...this.lines.values() ].map( ( { text , label , work , close } ) => {
			const buttons = [ [ label , work ] , ...close ? [ [ "ask.not_now" , close ] ] : [] ].map( ( [ label , work ] ) => Build.button( Text.get( label ) , work , "btn-outline-secondary btn-sm" ) );
			return Build.make( "div" , "shell-notice" , Build.make( "p" , "mb-0" , text ) , ...buttons );
		}));
	},

	close( name ) {
		this.closed.add( name );
		this.put( name , "" );
	},

	show( { helped , ending } ) {
		const texts = { link: "notices.helped" , reset: "notices.reset" , unlock: "notices.unlock" , added: "notices.added" , renamed: "notices.renamed" , placed: "notices.placed" };
		const lines = Object.entries( texts ).map( ( [ kind , text ] ) => {
			const those = helped.filter( ( { what } ) => what === kind );
			const names = [ ...new Set( those.map( ( { by } ) => by ) ) ].join( ", " );
			return those.length > 0 && Text.get( text , { names , time: Build.time( those.at( -1 ).at ) } );
		});
		this.put( "helped" , lines.filter( Boolean ).join( " " ) , "notices.read" , async () => {
			await Transport.send( "person.read_help" );
			this.put( "helped" , "" );
		});
		const said = ending.map( ( { instance , ends , is_over } ) => Text.get( is_over ? "notices.over" : "notices.ends" , { instance , day: ends && PeopleList.day( ends ) } ) );
		this.put( "ending" , said.join( " " ) , "history.close" , () => this.close( "ending" ) );
	},

	// askKey is for an owner who started over, or for a host that made up an owner. Only the person
	// can find out which, and nothing is sealed for the new key before they say so.
	askKey( owner ) {
		this.put( "key" , Text.get( "notices.key" ) , "notices.look" , async () => {
			const text = Text.get( "notices.key_text" , { fingerprint: OwnerKey.fingerprint( owner ) } );
			if ( !await Ask.show( Text.get( "notices.key_heading" ) , text , Text.get( "moved.yes" ) , Text.get( "ask.not_now" ) ) ) return;
			await Owner.trustOwner( owner );
			this.put( "key" , "" );
		});
	},
};
