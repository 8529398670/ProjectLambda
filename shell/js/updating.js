// What happens while the host is updated: requests are sent again, and a line says why nothing
// moves. Every answer goes by here.
const Updating = {
	// How long the host can be away before anyone hears of it, and how often it is asked then, in
	// milliseconds.
	QUIET: 5000,
	EVERY: 2000,
	// How long a request is sent again, and the longest wait in between.
	LASTS: 180_000,
	LONGEST_WAIT: 3000,
	isAway: false,
	// Whether anything answered when it was asked last, and be it that there is nobody.
	hasAnswer: false,
	// How long that can take, in milliseconds.
	ANSWERS: 5000,

	// heard takes the status of an answer. Before a new version answers, what is in between does,
	// and says that there is nobody.
	heard( status ) {
		if ( this.isAway || status !== 502 && status !== 503 ) return;
		this.isAway = true;
		this.wait();
	},

	// insist sends a request of a page again as long as the host is away. It has to be one that the
	// host does only once.
	// With `canWait` it is one that waits in this browser instead, if the host is away.
	async insist( page , send , canWait = false ) {
		const end = Date.now() + this.LASTS;
		let wasAway = false;
		for ( let tried = 0; ; tried++ ) {
			const envelope = await send();
			const { status , error } = envelope;
			if ( !error ) return envelope;
			const isLost = error.source === "browser" && error.code === "unreachable";
			wasAway ||= isLost && ( status === 502 || status === 503 ) || error.source === "host" && error.code === "updating";
			const wait = Math.min( 500 * 2 ** tried , this.LONGEST_WAIT ) * ( 0.75 + Math.random() / 2 );
			if ( canWait && Away.isAway ) return envelope;
			if ( !wasAway || !isLost && error.code !== "updating" || Date.now() + wait > end || !Page.isOpen( page ) ) return envelope;
			await new Promise( ( resolve ) => { setTimeout( resolve , wait ); } );
		}
	},

	async wait() {
		const start = Date.now();
		for ( ;; ) {
			await new Promise( ( resolve ) => { setTimeout( resolve , this.EVERY ); } );
			if ( await this.isBack() ) break;
			if ( Date.now() - start >= this.QUIET ) this.show( true );
		}
		this.isAway = false;
		this.show( false );
		// A whole screen that could not be shown is opened again.
		if ( !document.getElementById( "again" ).hidden ) Shell.open();
	},

	// isBack asks for something that a host gives only once it lets everyone in.
	async isBack() {
		this.hasAnswer = false;
		try {
			const { ok } = await fetch( "/_host/key" , { cache: "no-store" , signal: AbortSignal.timeout( this.ANSWERS ) } );
			this.hasAnswer = true;
			return ok;
		} catch {
			return false;
		}
	},

	show( isShown ) {
		const line = document.getElementById( "updating" );
		if ( line.hidden !== isShown ) return;
		line.hidden = !isShown;
		if ( isShown ) Screen.announce( line.textContent );
	},
};
