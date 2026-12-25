// The Activity screen: who did what, the newest first.
const ActivityList = {
	HEADING: "activity.heading",

	async show() {
		const list = Build.make( "div" , "shell-rows" );
		const older = Build.button( Text.get( "logs.older" ) , () => this.read( list , older ) );
		await this.read( list , older );
		return [ Build.line( Text.get( "activity.body" ) , "" ) , Build.card( "" , list , Build.buttons( older ) ) ];
	},

	// read adds what came before the last line that is shown.
	async read( list , older ) {
		const { items , next } = await Transport.send( "activity.list" , older.dataset.next ? { cursor: older.dataset.next } : {} );
		list.append( ...items.map( ( line ) => this.line( line ) ) );
		if ( !list.firstChild ) list.append( Build.empty( Text.get( "activity.none" ) ) );
		older.dataset.next = next;
		older.hidden = next === "";
	},

	// The names of verbs and of commands come from the host. One without a text is shown as it is.
	line( { at , by , name , device , what , about } ) {
		const said = Text.get( `activity.did_${what.replace( "." , "_" )}` ) || what;
		const who = by === "person" ? [ name , device ].filter( Boolean ).join( ", " ) : Text.get( `activity.by_${by}` );
		return Build.row( { icon: { host: "hdd" , machine: "terminal" }[ by ] ?? "person" , name: about ? `${said}: ${about}` : said , details: [ `${Build.time( at )} · ${who}` ] } );
	},
};
