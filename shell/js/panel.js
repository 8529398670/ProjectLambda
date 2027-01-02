// A dialog of the shell itself, over a page or over one of its screens.
const Panel = {
	// show puts something into it, and waits until it is closed. What was in it before goes.
	show( heading , ...inside ) {
		Capture.end();
		document.getElementById( "panel-heading" ).textContent = heading;
		document.getElementById( "panel-problem" ).textContent = "";
		const list = document.getElementById( "panel-list" );
		list.replaceChildren( ...inside.filter( Boolean ) );
		// A page can open it, and so choose when.
		Screen.rest( list );
		const dialog = document.getElementById( "panel" );
		return dialog.isOpen ? Promise.resolve() : dialog.show();
	},

	close() {
		document.getElementById( "panel" ).close();
	},

	// form is one whose problems show in the dialog, and not on the screen behind it.
	form( button , work , ...inside ) {
		const send = Build.make( "button" , "btn btn-primary" , button );
		const form = Build.make( "form" , "" , ...inside , Build.buttons( send ) );
		form.addEventListener( "submit" , async ( event ) => {
			event.preventDefault();
			if ( send.disabled ) return;
			const problem = document.getElementById( "panel-problem" );
			send.disabled = true;
			problem.textContent = "";
			try { await work(); } catch ( error ) { problem.textContent = Screen.sayingOf( error ); } finally { send.disabled = false; }
		});
		return form;
	},
};
