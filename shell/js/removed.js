// What a browser does that somebody removed: it deletes everything that it kept, and shows what
// its person wrote that the host does not take any more.
const Removed = {
	isBegun: false,

	start() {
		const copy = document.getElementById( "removed-copy" );
		const text = document.getElementById( "removed-text" );
		copy.addEventListener( "click" , () => Screen.copy( copy , text.value , text ) );
		document.getElementById( "removed-again" ).addEventListener( "click" , () => location.replace( "/" ) );
	},

	async begin() {
		if ( this.isBegun ) return;
		this.isBegun = true;
		Shell.turn++;
		// The keys for what waits are only in this browser now.
		Kept.isClosed = true;
		const texts = [];
		let closed = 0;
		try {
			Shell.setMain( ( await Device.read() )?.main ?? "" );
			// One that was under way asked the host. At an app's address there are only its keys.
			if ( !Shell.main ) await Owner.open().catch( () => Owner.open() );
			closed = await Waiting.load( true );
			texts.push( ...Waiting.sorted( Waiting.entries.values() ).filter( ( { kind } ) => kind === "docs" ).map( ( entry ) => WaitingPanel.textOf( entry ) ).filter( Boolean ) );
		} catch ( error ) {
			console.warn( error );
		}
		await Owner.wipe();
		Page.close();
		document.getElementById( "bar" ).hidden = true;
		document.getElementById( "removed-text" ).value = texts.join( "\n\n" );
		const more = document.getElementById( "removed-closed" );
		more.textContent = Text.get( "removed.closed" , { count: closed } );
		more.hidden = closed === 0;
		document.getElementById( "removed-wrote" ).hidden = texts.length === 0;
		Screen.show( "removed" );
	},
};
