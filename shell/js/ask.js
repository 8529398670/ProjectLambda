// A question or a message over everything else, also over the page of an app.
const Ask = {
	turn: Promise.resolve(),
	finish: null,
	// Whose dialog is open: a page, or nobody if the shell asks for itself.
	by: null,

	// How long the buttons do nothing at first. A page can choose when it is asked, and so
	// put a button under a press that was meant for something else.
	REST: 700,
	resting: 0,

	start() {
		document.getElementById( "ask-yes" ).addEventListener( "click" , () => this.close( true ) );
		document.getElementById( "ask-no" ).addEventListener( "click" , () => this.close( false ) );
		// Whatever the page asks, there is a way out of it.
		document.getElementById( "ask-leave" ).addEventListener( "click" , () => {
			this.close( false );
			history.pushState( null , "" , "/" );
			Shell.open();
		} );
		document.getElementById( "ask-input" ).addEventListener( "keydown" , ( event ) => {
			if ( event.key === "Enter" && !event.isComposing ) document.getElementById( "ask-yes" ).click();
		} );
		document.getElementById( "ask" ).addEventListener( "cancel" , ( event ) => {
			event.preventDefault();
			this.close( false );
		} );
	},

	// show asks one question at a time and gives true for yes. The keys go to no button at
	// first, because someone may be typing. Without a text for no, there is only one button.
	// With a value, there is a field with it, and the answer is what is in it then, or null
	// for no. `isWanted` says whether the question still counts when its turn comes. `by` is
	// the page that asks, and `signal` ends the question when the page does not wait for it
	// any more. With `canLeave`, there is a button to go home.
	show( heading , text , yes , no , { value , isWanted = () => true , by = null , signal , canLeave = false } = {} ) {
		const answer = this.turn.then( () => new Promise( ( resolve ) => {
			const hasField = value !== undefined;
			if ( !isWanted() || signal?.aborted ) return resolve( hasField ? null : false );
			for ( const [ id , said ] of Object.entries( { heading , text , yes , no } ) ) document.getElementById( `ask-${id}` ).textContent = said;
			document.getElementById( "ask-no" ).hidden = no === "";
			document.getElementById( "ask-leave" ).hidden = !canLeave;
			const input = document.getElementById( "ask-input" );
			input.hidden = !hasField;
			input.value = value ?? "";
			const finish = ( isYes ) => resolve( !hasField ? isYes : isYes ? input.value : null );
			this.finish = finish;
			this.by = by;
			signal?.addEventListener( "abort" , () => { if ( this.finish === finish ) this.close( false ); } , { once: true } );
			this.rest( true );
			this.resting = setTimeout( () => this.rest( false ) , this.REST );
			document.getElementById( "ask" ).showModal();
			document.getElementById( hasField ? "ask-input" : "ask-heading" ).focus();
		} ) );
		this.turn = answer;
		return answer;
	},

	rest( isResting ) {
		for ( const id of [ "ask-yes" , "ask-no" ] ) document.getElementById( id ).disabled = isResting;
	},

	// drop ends the question of a page, if that is the one that is open.
	drop( by ) {
		if ( by !== null && this.by === by ) this.close( false );
	},

	close( isYes = false ) {
		clearTimeout( this.resting );
		document.getElementById( "ask" ).close();
		this.finish?.( isYes );
		this.finish = null;
		this.by = null;
	},
};
