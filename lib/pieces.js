// The ready-made pieces: elements whose names start with host-. They work with the keyboard, by
// touch and with a screen reader, and have the colors of the theme. They keep what is in them
// where the page can reach it, so its own styles and scripts work there too.
( () => {
	// Everything in an element that can have the focus and is on the screen.
	const reachable = ( within ) => [ ...within.querySelectorAll( "a[href], button, input, select, textarea, summary, [tabindex]" ) ]
		.filter( ( element ) => !element.disabled && element.tabIndex >= 0 && element.checkVisibility() );

	let lastId = 0;
	const idOf = ( element ) => ( element.id ||= `piece-${++lastId}` );

	function make( tag , look , ...inside ) {
		const element = document.createElement( tag );
		if ( look ) element.className = look;
		element.append( ...inside );
		return element;
	}

	function button( text , look , press ) {
		const button = make( "button" , `btn ${look}` , text );
		button.type = "button";
		button.addEventListener( "click" , press );
		return button;
	}

	function icon( name ) {
		const icon = make( "i" , `bi bi-${name}` );
		icon.setAttribute( "aria-hidden" , "true" );
		return icon;
	}

	// The pieces are in pages and in the shell. A page has the few words of the host and the
	// screen reader from the library, and the shell has them itself.
	const isPage = () => typeof host !== "undefined";
	const word = ( name , values ) => ( isPage() ? host.word( name , values ) : Text.get( `pieces.${name}` , values ) );
	const announce = ( text ) => { if ( isPage() ) host.announce( text ).catch( () => {} ); else Screen.announce( text ); };

	// Nothing starts before everything in the document has arrived, and in a page not before the
	// words are there.
	let isReady = false;
	const ready = new Promise( ( resolve ) => {
		if ( document.readyState === "loading" ) addEventListener( "DOMContentLoaded" , resolve , { once: true } ); else resolve();
	}).then( () => isPage() && host.ready ).then( () => { isReady = true; } );

	// What is the same in every piece: start runs once, when it is in the document with all that
	// is in it. One that has nothing to start with yet gives false, and is asked again when it
	// is put into the document again.
	class Piece extends HTMLElement {
		#isStarted = false;

		get isStarted() {
			return this.#isStarted;
		}

		connectedCallback() {
			if ( isReady ) this.#begin(); else ready.then( () => this.#begin() );
		}

		#begin() {
			const start = () => { if ( !this.#isStarted && this.isConnected ) this.#isStarted = this.start() !== false; };
			start();
			// The pieces in it can start a moment later than this one.
			if ( !this.#isStarted ) queueMicrotask( start );
		}
	}

	// A dialog over everything else. What is in it is on the screen only while it is open. show
	// opens it and gives what it was closed with: the data-close of the button that was pressed,
	// or nothing for Escape. Its first heading is its name.
	class HostDialog extends HTMLElement {
		#dialog = null;
		#finish = null;
		#before = null;

		get isOpen() {
			return this.#dialog?.open ?? false;
		}

		// The browser's own dialog is made only now, when everything in it has arrived.
		#build() {
			if ( this.#dialog ) return;
			this.#dialog = document.createElement( "dialog" );
			this.#dialog.append( ...this.childNodes );
			this.append( this.#dialog );
			const about = this.getAttribute( "aria-describedby" );
			if ( about ) this.#dialog.setAttribute( "aria-describedby" , about );
			this.removeAttribute( "aria-describedby" );
			this.dress( this.#dialog );
			this.#dialog.addEventListener( "cancel" , ( event ) => {
				// A field for a file sends one too.
				if ( event.target !== this.#dialog ) return;
				event.preventDefault();
				this.close();
			});
			this.#dialog.addEventListener( "click" , ( event ) => {
				const button = event.target.closest( "[data-close]" );
				if ( button ) this.close( button.dataset.close );
			});
			this.#dialog.addEventListener( "keydown" , ( event ) => this.#turn( event ) );
			// A browser closes it by itself when Escape is pressed again and again.
			this.#dialog.addEventListener( "close" , () => { if ( !this.isOpen ) this.#end(); } );
		}

		// turn leads from the last thing in it to the first, and back. The browser would go on in
		// the bar, and from there Escape does not close it.
		#turn( event ) {
			if ( event.key !== "Tab" || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey ) return;
			const all = reachable( this.#dialog );
			const at = all.indexOf( document.activeElement );
			const isEnd = event.shiftKey ? at <= 0 : at === all.length - 1;
			if ( !isEnd ) return;
			event.preventDefault();
			all.at( event.shiftKey ? -1 : 0 )?.focus();
		}

		// dress is for a piece that is a dialog with something more in it.
		dress() {}

		show() {
			this.#build();
			if ( this.isOpen ) this.close();
			const heading = this.#dialog.querySelector( "h1, h2, h3, h4" );
			if ( heading ) this.#dialog.setAttribute( "aria-labelledby" , idOf( heading ) );
			this.#before = document.activeElement;
			this.setAttribute( "open" , "" );
			this.#dialog.showModal();
			const start = this.#dialog.querySelector( "[autofocus]" ) ?? heading ?? reachable( this.#dialog )[ 0 ];
			if ( start === heading && heading ) {
				heading.tabIndex = -1;
				heading.dataset.pieceStart = "";
			}
			start?.focus();
			return new Promise( ( resolve ) => { this.#finish = resolve; } );
		}

		close( answer ) {
			if ( !this.isOpen ) return;
			this.#dialog.close();
			this.#end( answer );
		}

		#end( answer ) {
			if ( !this.#finish ) return;
			this.removeAttribute( "open" );
			if ( this.#before?.isConnected ) this.#before.focus();
			const finish = this.#finish;
			this.#finish = null;
			finish( answer );
			this.dispatchEvent( new CustomEvent( "close" , { detail: answer } ) );
		}
	}

	// A button and the list that it opens. The first element in it is the button, and the second
	// one has the buttons and links of the list. It sends the event open before it opens, for a
	// list that is made only then.
	class HostMenu extends Piece {
		#typed = "";
		#typedAt = 0;
		// Ends what it hears of the rest of the window, which is only while it is open.
		#open = null;

		get #button() {
			return this.children[ 0 ];
		}

		get #list() {
			return this.children[ 1 ];
		}

		get #items() {
			return [ ...this.#list.querySelectorAll( "a[href], button" ) ].filter( ( item ) => !item.disabled && item.checkVisibility() );
		}

		get isOpen() {
			return this.#open !== null;
		}

		start() {
			if ( this.children.length < 2 ) return false;
			this.#list.setAttribute( "role" , "menu" );
			this.#list.setAttribute( "aria-labelledby" , idOf( this.#button ) );
			this.#list.hidden = true;
			this.#button.setAttribute( "aria-haspopup" , "menu" );
			this.#button.setAttribute( "aria-expanded" , "false" );
			this.#button.setAttribute( "aria-controls" , idOf( this.#list ) );
			this.#button.addEventListener( "click" , () => { if ( this.isOpen ) this.close(); else this.open(); } );
			this.addEventListener( "keydown" , ( event ) => this.#press( event ) );
			this.#list.addEventListener( "click" , ( event ) => { if ( event.target.closest( "a, button" ) ) this.close(); } );
			this.addEventListener( "focusout" , ( { relatedTarget } ) => { if ( this.isOpen && relatedTarget && !this.contains( relatedTarget ) ) this.close( false ); } );
		}

		disconnectedCallback() {
			if ( this.isOpen ) this.close( false );
		}

		open( at = 0 ) {
			if ( this.isOpen ) return;
			this.dispatchEvent( new Event( "open" ) );
			for ( const item of this.#list.querySelectorAll( "a, button" ) ) {
				item.setAttribute( "role" , "menuitem" );
				item.tabIndex = -1;
			}
			this.#typed = "";
			this.#list.hidden = false;
			this.#button.setAttribute( "aria-expanded" , "true" );
			this.#open = new AbortController();
			const { signal } = this.#open;
			const leave = () => this.close( false );
			document.addEventListener( "pointerdown" , ( { target } ) => { if ( !this.contains( target ) ) leave(); } , { capture: true , signal } );
			// A press in the frame of a page is seen only as this.
			for ( const name of [ "blur" , "resize" ] ) addEventListener( name , leave , { signal } );
			this.#place();
			// The text can get larger, or the page can fill the list later.
			const sizes = new ResizeObserver( () => this.#place() );
			sizes.observe( this.#list );
			signal.addEventListener( "abort" , () => sizes.disconnect() );
			this.#items.at( at )?.focus();
		}

		close( isBack = true ) {
			this.#open?.abort();
			this.#open = null;
			this.#list.hidden = true;
			this.#button.setAttribute( "aria-expanded" , "false" );
			if ( isBack ) this.#button.focus();
		}

		// place puts the list under the button, or over it where there is more room, and always
		// inside the window.
		#place() {
			const { style } = this.#list;
			Object.assign( style , { top: "0" , left: "0" , maxHeight: "" } );
			const [ button , list ] = [ this.#button.getBoundingClientRect() , this.#list.getBoundingClientRect() ];
			const [ wide , high , gap ] = [ document.documentElement.clientWidth , window.innerHeight , 4 ];
			const [ above , below ] = [ button.top - 2 * gap , high - button.bottom - 2 * gap ];
			const isBelow = list.height <= below || below >= above;
			const height = Math.min( list.height , isBelow ? below : above );
			style.maxHeight = `${height}px`;
			style.top = `${isBelow ? button.bottom + gap : button.top - gap - height}px`;
			const isAtEnd = button.left + list.width > wide - 2 * gap;
			style.left = `${Math.max( 2 * gap , isAtEnd ? Math.min( button.right , wide - 2 * gap ) - list.width : button.left )}px`;
		}

		#press( event ) {
			const { key } = event;
			if ( !this.isOpen ) {
				if ( event.target !== this.#button || ![ "ArrowDown" , "ArrowUp" ].includes( key ) ) return;
				event.preventDefault();
				return this.open( key === "ArrowDown" ? 0 : -1 );
			}
			const items = this.#items;
			const at = items.indexOf( document.activeElement );
			const to = { ArrowDown: ( at + 1 ) % items.length , ArrowUp: ( at - 1 + items.length ) % items.length , Home: 0 , End: items.length - 1 }[ key ];
			if ( key === "Tab" ) return this.close();
			if ( key === "Escape" ) this.close();
			else if ( to !== undefined ) items[ to ]?.focus();
			else if ( key.length === 1 && key !== " " && !event.ctrlKey && !event.metaKey && !event.altKey ) this.#find( key , items , at );
			else return;
			event.preventDefault();
			event.stopPropagation();
		}

		// find goes to the next item that starts with what was typed in the last moment.
		#find( key , items , at ) {
			this.#typed = Date.now() - this.#typedAt > 700 ? key : this.#typed + key;
			this.#typedAt = Date.now();
			// The same letter again goes on to the next one.
			if ( [ ...this.#typed ].every( ( letter ) => letter === key ) ) this.#typed = key;
			const from = this.#typed.length > 1 ? at : at + 1;
			const order = [ ...items.slice( from ) , ...items.slice( 0 , from ) ];
			order.find( ( item ) => item.textContent.trim().toLowerCase().startsWith( this.#typed.toLowerCase() ) )?.focus();
		}
	}

	// A dialog at the side, and over the whole width of a phone. With a view, the address is that
	// one while it is open, and closing it leads back to where it was opened. A page that is
	// opened at such an address shows its panel with the same view, and `home` is then where
	// closing it leads, or /.
	class HostPanel extends HostDialog {
		#view = null;
		#before = "/";
		#stop = null;

		dress( dialog ) {
			const close = button( "" , "btn-link host-panel-close" , () => this.close() );
			close.append( icon( "x-lg" ) );
			close.setAttribute( "aria-label" , word( "close" ) );
			dialog.append( close );
		}

		show( view = null ) {
			if ( this.isOpen ) {
				// Another one in its place keeps the way back.
				this.#leave();
				super.close();
			} else if ( view !== null ) {
				this.#before = host.view === view ? this.getAttribute( "home" ) ?? "/" : host.view;
			}
			const answer = super.show();
			if ( view !== null ) {
				this.#view = view;
				if ( host.view !== view ) host.go( view ).catch( ( error ) => reportError( error ) );
				// Back or forward led elsewhere, so there is no way to go.
				this.#stop = host.on( "view" , ( now ) => {
					if ( now === this.#view ) return;
					this.#leave();
					super.close();
				});
			}
			return answer;
		}

		#leave() {
			this.#stop?.();
			this.#stop = null;
			this.#view = null;
		}

		close( answer ) {
			if ( !this.isOpen ) return;
			const hasView = this.#view !== null;
			this.#leave();
			super.close( answer );
			if ( hasView ) host.go( this.#before , { back: true } ).catch( ( error ) => reportError( error ) );
		}
	}

	// Tabs. The first element in it has the buttons, and those after it are what each of them
	// shows, in the same order. If there are fewer of them, the last one belongs to all the
	// other tabs, and the page fills it when it hears change. `at` is the number of the open tab.
	class HostTabs extends Piece {
		#at = 0;

		get #tabs() {
			return [ ...this.children[ 0 ].querySelectorAll( "button" ) ];
		}

		#panelOf( at ) {
			return this.children[ Math.min( at + 1 , this.children.length - 1 ) ];
		}

		get at() {
			return this.#at;
		}

		// Nobody hears of a change that the page makes itself.
		set at( at ) {
			this.#at = at;
			if ( this.isStarted ) this.#draw();
		}

		start() {
			if ( this.children.length < 2 || this.#tabs.length === 0 ) return false;
			const [ row ] = this.children;
			row.classList.add( "host-tabs" );
			row.setAttribute( "role" , "tablist" );
			const name = this.getAttribute( "aria-label" );
			if ( name ) row.setAttribute( "aria-label" , name );
			this.removeAttribute( "aria-label" );
			row.addEventListener( "click" , ( { target } ) => this.#choose( this.#tabs.indexOf( target.closest( "button" ) ) ) );
			row.addEventListener( "keydown" , ( event ) => {
				const tabs = this.#tabs;
				const at = tabs.indexOf( document.activeElement );
				const to = { ArrowRight: ( at + 1 ) % tabs.length , ArrowLeft: ( at - 1 + tabs.length ) % tabs.length , Home: 0 , End: tabs.length - 1 }[ event.key ];
				if ( at < 0 || to === undefined || event.ctrlKey || event.metaKey || event.altKey ) return;
				event.preventDefault();
				this.#choose( to );
			});
			this.#draw();
			return true;
		}

		#choose( at ) {
			if ( at < 0 ) return;
			if ( at !== this.#at ) {
				this.at = at;
				this.dispatchEvent( new CustomEvent( "change" , { detail: at } ) );
			}
			// Whoever hears of it can have gone back to the tab from before.
			this.#tabs[ this.#at ]?.focus();
		}

		#draw() {
			const tabs = this.#tabs;
			const shown = this.#panelOf( this.#at );
			for ( const panel of [ ...this.children ].slice( 1 ) ) panel.hidden = panel !== shown;
			for ( const [ at , tab ] of tabs.entries() ) {
				tab.type = "button";
				tab.setAttribute( "role" , "tab" );
				tab.setAttribute( "aria-selected" , String( at === this.#at ) );
				tab.setAttribute( "aria-controls" , idOf( this.#panelOf( at ) ) );
				tab.tabIndex = at === this.#at ? 0 : -1;
			}
			shown.setAttribute( "role" , "tabpanel" );
			if ( tabs[ this.#at ] ) shown.setAttribute( "aria-labelledby" , idOf( tabs[ this.#at ] ) );
		}
	}

	// A list whose items can be moved: by dragging, after a long press on a touch screen, and with
	// a menu that each item gets, in its element with data-move or at its end. Items can go to
	// another list with the same `group`, and aria-label is the name of a list. With `across`,
	// its items are beside each other, and with `disabled` none of them can be moved for now.
	// Before an item is moved, the event move says so, with item, from, to, and before, the item
	// that it comes before or null. preventDefault leaves it where it was. A child with data-fixed
	// is no item and stays, such as a <div> with a button to add one.
	class HostList extends Piece {
		// How long a finger rests on an item before it can be dragged, in milliseconds, and how
		// far a pointer goes before that counts, in pixels.
		static REST = 400;
		static FAR = 6;
		// How close to an edge what scrolls does so, and how far at most in each picture.
		static EDGE = 56;
		static STEP = 14;

		// The drag that goes on, of any list. There is only one.
		static drag = null;

		get items() {
			return [ ...this.children ].filter( ( { dataset } ) => dataset.fixed === undefined && dataset.pieceMark === undefined );
		}

		start() {
			if ( !this.hasAttribute( "role" ) ) this.setAttribute( "role" , "list" );
			const dress = () => {
				for ( const part of this.children ) if ( part.dataset.pieceMark === undefined && !part.hasAttribute( "role" ) ) part.setAttribute( "role" , "listitem" );
				for ( const item of this.items ) this.#dress( item );
			};
			dress();
			new MutationObserver( dress ).observe( this , { childList: true } );
			this.addEventListener( "pointerdown" , ( event ) => this.#hold( event ) );
			// The browser would scroll with the finger, or open its own menu.
			this.addEventListener( "touchmove" , ( event ) => { if ( HostList.drag?.isMoving && event.cancelable ) event.preventDefault(); } , { passive: false } );
			this.addEventListener( "contextmenu" , ( event ) => { if ( HostList.drag?.isTouch ) event.preventDefault(); } );
			// A picture or a link would be dragged by the browser.
			this.addEventListener( "dragstart" , ( event ) => { if ( this.#itemAt( event.target ) ) event.preventDefault(); } );
		}

		nameOf( item ) {
			if ( item.dataset.name ) return item.dataset.name;
			const copy = ( item.querySelector( "h1, h2, h3, h4, strong" ) ?? item ).cloneNode( true );
			for ( const menu of copy.querySelectorAll( "host-menu" ) ) menu.remove();
			return copy.textContent.trim().slice( 0 , 60 );
		}

		#dress( item ) {
			if ( [ ...item.querySelectorAll( "host-menu[data-piece-move]" ) ].some( ( menu ) => menu.closest( "host-list" ) === this ) ) return;
			const press = make( "button" , "btn btn-link host-list-move" , icon( this.hasAttribute( "across" ) ? "arrow-left-right" : "arrow-down-up" ) );
			press.type = "button";
			const list = make( "div" , "" );
			const menu = make( "host-menu" , "" , press , list );
			menu.dataset.pieceMove = "";
			// The name can have changed since.
			const name = () => press.setAttribute( "aria-label" , word( "move" , { name: this.nameOf( item ) } ) );
			name();
			press.addEventListener( "focus" , name );
			menu.addEventListener( "open" , () => list.replaceChildren( ...HostList.#listOf( item )?.#ways( item ) ?? [] ) );
			const place = [ ...item.querySelectorAll( "[data-move]" ) ].find( ( place ) => place.closest( "host-list" ) === this );
			( place ?? item ).append( menu );
		}

		static #listOf( item ) {
			return item.parentElement?.closest( "host-list" );
		}

		// others gives every list that an item of this one can go to.
		get #others() {
			const group = this.getAttribute( "group" );
			return group === null ? [] : [ ...document.querySelectorAll( "host-list" ) ].filter( ( list ) => list !== this && list.getAttribute( "group" ) === group );
		}

		// ways gives the buttons of the menu for where an item can go.
		#ways( item ) {
			const items = this.items;
			const at = items.indexOf( item );
			const last = items.length - 1;
			const [ up , down , top , bottom ] = this.hasAttribute( "across" ) ? [ "left" , "right" , "first" , "last" ] : [ "up" , "down" , "top" , "bottom" ];
			const way = ( name , to , before ) => {
				const way = make( "button" , "" , name );
				way.type = "button";
				way.addEventListener( "click" , () => this.move( item , to , before , true ) );
				return way;
			};
			return [
				at > 0 && way( word( up ) , this , items[ at - 1 ] ),
				at < last && way( word( down ) , this , items[ at + 2 ] ?? null ),
				at > 1 && way( word( top ) , this , items[ 0 ] ),
				at < last - 1 && way( word( bottom ) , this , null ),
				...this.#others.map( ( list ) => way( word( "to_list" , { name: list.getAttribute( "aria-label" ) ?? "" } ) , list , null ) ),
			].filter( Boolean );
		}

		// move puts an item somewhere else, unless whoever hears of it says no.
		move( item , to , before = null , hasFocus = false ) {
			const said = new CustomEvent( "move" , { bubbles: true , cancelable: true , detail: { item , from: this , to , before } } );
			if ( !this.dispatchEvent( said ) ) return;
			// A page that draws its lists again has made another item of it.
			if ( item.isConnected ) {
				if ( before === null ) to.#end( item ); else to.insertBefore( item , before );
			}
			if ( hasFocus && item.isConnected ) item.querySelector( "host-menu[data-piece-move] > button" )?.focus();
			const values = { name: this.nameOf( item ) , at: to.items.indexOf( item ) + 1 , of: to.items.length , list: to.getAttribute( "aria-label" ) ?? "" };
			announce( word( to === this ? "moved" : "moved_to" , values ) );
		}

		// What is fixed can be after the items too, such as a button that adds one.
		#end( item ) {
			const last = this.items.filter( ( other ) => other !== item ).at( -1 );
			if ( last ) last.after( item ); else this.prepend( item );
		}

		#itemAt( target ) {
			if ( !( target instanceof Element ) || target.closest( "host-list" ) !== this ) return null;
			return this.items.find( ( item ) => item.contains( target ) );
		}

		// hold is the start of what can become a drag.
		#hold( event ) {
			const item = this.#itemAt( event.target );
			if ( !item || this.hasAttribute( "disabled" ) || event.button !== 0 || !event.isPrimary || HostList.drag ) return;
			if ( event.target.closest( "input, textarea, select, [contenteditable], [role=menu], dialog, host-menu[data-piece-move] > button" ) ) return;
			const stop = new AbortController();
			const { signal } = stop;
			const drag = { list: this , item , stop , isTouch: event.pointerType !== "mouse" , isMoving: false , x: event.clientX , y: event.clientY , fromX: event.clientX , fromY: event.clientY };
			HostList.drag = drag;
			const isIt = ( { pointerId } ) => pointerId === event.pointerId;
			if ( drag.isTouch ) drag.timer = setTimeout( () => this.#lift( drag ) , HostList.REST );
			addEventListener( "pointermove" , ( move ) => {
				if ( !isIt( move ) ) return;
				Object.assign( drag , { x: move.clientX , y: move.clientY } );
				if ( drag.isMoving || Math.hypot( drag.x - drag.fromX , drag.y - drag.fromY ) < HostList.FAR ) return;
				// A finger that moves at once scrolls.
				if ( drag.isTouch ) this.#drop( false ); else this.#lift( drag );
			} , { capture: true , signal } );
			addEventListener( "pointerup" , ( end ) => { if ( isIt( end ) ) this.#drop( true ); } , { capture: true , signal } );
			addEventListener( "pointercancel" , ( end ) => { if ( isIt( end ) ) this.#drop( false ); } , { capture: true , signal } );
			addEventListener( "blur" , () => this.#drop( false ) , { signal } );
			addEventListener( "keydown" , ( press ) => {
				if ( press.key !== "Escape" || !drag.isMoving ) return;
				press.preventDefault();
				press.stopPropagation();
				this.#drop( false );
			} , { capture: true , signal } );
		}

		#lift( drag ) {
			if ( !drag.item.isConnected ) return this.#drop( false );
			drag.isMoving = true;
			const box = drag.item.getBoundingClientRect();
			// A picture of it goes with the pointer. The item itself stays, because a browser ends
			// a touch whose element is moved.
			drag.picture = drag.item.cloneNode( true );
			for ( const element of [ drag.picture , ...drag.picture.querySelectorAll( "[id]" ) ] ) element.removeAttribute( "id" );
			drag.picture.classList.add( "host-list-picture" );
			drag.picture.inert = true;
			Object.assign( drag.picture.style , { width: `${box.width}px` , height: `${box.height}px` , left: `${box.left}px` , top: `${box.top}px` } );
			drag.picture.setAttribute( "aria-hidden" , "true" );
			( drag.item.closest( "dialog" ) ?? document.body ).append( drag.picture );
			drag.mark = make( "div" , "host-list-mark" );
			drag.mark.dataset.pieceMark = "";
			drag.mark.setAttribute( "aria-hidden" , "true" );
			drag.item.dataset.pieceMoving = "";
			document.documentElement.classList.add( "host-list-drags" );
			getSelection().removeAllRanges();
			if ( drag.isTouch ) navigator.vibrate?.( 10 );
			const draw = () => {
				if ( !drag.isMoving ) return;
				if ( !drag.item.isConnected ) return this.#drop( false );
				drag.picture.style.transform = `translate(${drag.x - drag.fromX}px, ${drag.y - drag.fromY}px)`;
				this.#aim( drag );
				requestAnimationFrame( draw );
			};
			draw();
		}

		// aim finds where the item would go, marks it, and scrolls near an edge.
		#aim( drag ) {
			const { x , y , mark , item } = drag;
			const under = document.elementFromPoint( x , y );
			if ( !under ) return;
			for ( let part = under; part; part = part.parentElement ) this.#scroll( part , x , y );
			const allowed = [ this , ...this.#others ];
			let to = under.closest( "host-list" );
			while ( to && !allowed.includes( to ) ) to = to.parentElement?.closest( "host-list" );
			// Beside every list it stays where it was marked last.
			if ( !to || item.contains( to ) ) return;
			const isAcross = to.hasAttribute( "across" );
			const before = to.items.filter( ( other ) => other !== item ).find( ( other ) => {
				const box = other.getBoundingClientRect();
				const [ point , middle ] = isAcross ? [ x , box.left + box.width / 2 ] : [ y , box.top + box.height / 2 ];
				return point < middle;
			}) ?? null;
			if ( drag.to === to && drag.before === before && mark.isConnected ) return;
			Object.assign( drag , { to , before } );
			mark.classList.toggle( "is-across" , isAcross );
			if ( before ) before.before( mark ); else to.#end( mark );
		}

		#scroll( part , x , y ) {
			const style = getComputedStyle( part );
			const isRoot = part === document.scrollingElement;
			const box = isRoot ? { left: 0 , top: 0 , right: innerWidth , bottom: innerHeight } : part.getBoundingClientRect();
			const { EDGE , STEP } = HostList;
			const by = ( at , start , end ) => {
				const [ before , after ] = [ start + EDGE - at , at - end + EDGE ];
				return before > 0 ? -STEP * Math.min( 1 , before / EDGE ) : after > 0 ? STEP * Math.min( 1 , after / EDGE ) : 0;
			};
			const can = ( overflow ) => isRoot || /auto|scroll/.test( overflow );
			if ( part.scrollHeight > part.clientHeight && can( style.overflowY ) ) part.scrollTop += by( y , box.top , box.bottom );
			if ( part.scrollWidth > part.clientWidth && can( style.overflowX ) ) part.scrollLeft += by( x , box.left , box.right );
		}

		#drop( isDone ) {
			const { drag } = HostList;
			if ( !drag ) return;
			HostList.drag = null;
			clearTimeout( drag.timer );
			drag.stop.abort();
			if ( !drag.isMoving ) return;
			drag.isMoving = false;
			drag.picture.remove();
			drag.mark.remove();
			delete drag.item.dataset.pieceMoving;
			document.documentElement.classList.remove( "host-list-drags" );
			// The browser takes the end of a drag for a press on what is there.
			const quiet = ( event ) => { event.preventDefault(); event.stopPropagation(); };
			addEventListener( "click" , quiet , { capture: true , once: true } );
			setTimeout( () => removeEventListener( "click" , quiet , true ) , 50 );
			if ( !isDone || !drag.to || !drag.item.isConnected ) return;
			const items = this.items;
			const isSame = drag.to === this && ( items[ items.indexOf( drag.item ) + 1 ] ?? null ) === drag.before;
			if ( !isSame ) this.move( drag.item , drag.to , drag.before );
		}
	}

	// A label, what is filled in, and a help and an error that belong to it. The help is the
	// element with data-help. The attribute error, or the property, has what is wrong, and
	// without one nothing is.
	class HostField extends Piece {
		static observedAttributes = [ "error" ];
		#problem = null;

		get control() {
			return this.querySelector( "input, select, textarea" );
		}

		get error() {
			return this.getAttribute( "error" ) ?? "";
		}

		set error( text ) {
			if ( text ) this.setAttribute( "error" , text ); else this.removeAttribute( "error" );
		}

		attributeChangedCallback() {
			if ( this.isStarted ) this.#draw();
		}

		start() {
			const { control } = this;
			const label = this.querySelector( "label" );
			if ( !control || !label ) return false;
			label.htmlFor = idOf( control );
			if ( !label.className ) label.className = "form-label";
			if ( !control.className ) control.className = control.matches( "select" ) ? "form-select" : "form-control";
			this.querySelector( "[data-help]" )?.classList.add( "form-text" );
			this.#draw();
			return true;
		}

		#draw() {
			const { control , error } = this;
			if ( error ) {
				this.#problem ??= make( "p" , "host-field-error" );
				this.#problem.textContent = error;
				control.closest( ".input-group" )?.after( this.#problem );
				if ( !this.#problem.isConnected ) control.after( this.#problem );
				control.setAttribute( "aria-invalid" , "true" );
			} else {
				this.#problem?.remove();
				control.removeAttribute( "aria-invalid" );
			}
			const about = [ error && this.#problem , this.querySelector( "[data-help]" ) ].filter( Boolean ).map( idOf );
			if ( about.length > 0 ) control.setAttribute( "aria-describedby" , about.join( " " ) ); else control.removeAttribute( "aria-describedby" );
		}
	}

	// The browser's own field for a day, a time or both. The attribute kind is date, time or
	// datetime. value is as in RFC 3339: 2026-12-24, 09:30 or 2026-12-24T08:30:00Z.
	class HostDate extends HTMLElement {
		#input = make( "input" , "form-control" );

		connectedCallback() {
			if ( this.#input.isConnected ) return;
			this.#input.type = { time: "time" , datetime: "datetime-local" }[ this.getAttribute( "kind" ) ] ?? "date";
			for ( const name of [ "required" , "disabled" ] ) this.#input[ name ] = this.hasAttribute( name );
			for ( const name of [ "min" , "max" ] ) if ( this.hasAttribute( name ) ) this.#input[ name ] = this.#read( this.getAttribute( name ) );
			this.append( this.#input );
			if ( this.hasAttribute( "value" ) ) this.value = this.getAttribute( "value" );
		}

		get #isBoth() {
			return this.getAttribute( "kind" ) === "datetime";
		}

		// read gives what the field takes, which is the time where the browser is.
		#read( value ) {
			if ( !value || !this.#isBoth ) return value ?? "";
			const time = new Date( value );
			if ( Number.isNaN( time.getTime() ) ) return "";
			const two = ( number ) => String( number ).padStart( 2 , "0" );
			return `${String( time.getFullYear() ).padStart( 4 , "0" )}-${two( time.getMonth() + 1 )}-${two( time.getDate() )}T${two( time.getHours() )}:${two( time.getMinutes() )}`;
		}

		// value is null while nothing is chosen.
		get value() {
			const { value } = this.#input;
			if ( !value ) return null;
			return this.#isBoth ? new Date( value ).toISOString().replace( /\.\d+Z$/ , "Z" ) : value;
		}

		set value( value ) {
			this.#input.value = this.#read( value );
		}
	}

	// Choosing files or dropping them, with how far each is and a button to stop it. They are
	// attached to the doc that the attributes collection and doc name. For each, done says what
	// the host knows of it then. A page that does something else with the files gives a function
	// as send, which gets the file and { onProgress , signal }.
	class HostFile extends Piece {
		send = null;
		#input = null;
		#rows = null;

		start() {
			this.#input = make( "input" , "" );
			Object.assign( this.#input , { type: "file" , hidden: true } );
			const choose = button( word( this.hasAttribute( "multiple" ) ? "choose_files" : "choose_file" ) , "btn-outline-secondary" , () => {
				// These can have changed since.
				this.#input.multiple = this.hasAttribute( "multiple" );
				this.#input.accept = this.getAttribute( "accept" ) ?? "";
				this.#input.click();
			});
			choose.prepend( icon( "upload" ) , " " );
			this.#input.addEventListener( "change" , () => {
				const files = [ ...this.#input.files ];
				this.#input.value = "";
				this.#take( files );
			});
			this.#rows = make( "div" , "host-file-rows" );
			const drop = make( "span" , "host-file-drop" , word( "drop" ) );
			this.append( make( "div" , "host-file-place" , choose , drop , this.#input ) , this.#rows );
			for ( const name of [ "dragenter" , "dragover" ] ) this.addEventListener( name , ( event ) => {
				if ( !event.dataTransfer?.types.includes( "Files" ) ) return;
				event.preventDefault();
				event.dataTransfer.dropEffect = "copy";
				this.classList.add( "is-over" );
			});
			this.addEventListener( "dragleave" , ( { relatedTarget } ) => { if ( !this.contains( relatedTarget ) ) this.classList.remove( "is-over" ); } );
			this.addEventListener( "drop" , ( event ) => {
				event.preventDefault();
				this.classList.remove( "is-over" );
				const files = [ ...event.dataTransfer.files ];
				this.#take( this.hasAttribute( "multiple" ) ? files : files.slice( 0 , 1 ) );
			});
		}

		#take( files ) {
			for ( const file of files ) this.#put( file );
		}

		async #put( file ) {
			const stop = new AbortController();
			const [ bar , said ] = [ make( "progress" , "" ) , make( "span" , "host-file-said" ) ];
			bar.max = Math.max( file.size , 1 );
			bar.value = 0;
			bar.setAttribute( "aria-label" , file.name );
			const cancel = button( word( "cancel" ) , "btn-outline-secondary btn-sm" , () => stop.abort() );
			cancel.setAttribute( "aria-label" , word( "cancel_file" , { name: file.name } ) );
			const row = make( "div" , "host-file-row" , make( "span" , "host-file-name" , file.name ) , bar , said , cancel );
			this.#rows.append( row );
			const options = { signal: stop.signal , onProgress: ( { sent , size } ) => {
				bar.value = sent;
				said.textContent = new Intl.NumberFormat( [] , { style: "percent" } ).format( size > 0 ? sent / size : 1 );
			}};
			try {
				const send = this.send ?? ( ( file , options ) => host.files.put( this.getAttribute( "collection" ) , this.getAttribute( "doc" ) , file , options ) );
				const made = await send( file , options );
				row.remove();
				announce( word( "file_done" , { name: file.name } ) );
				this.dispatchEvent( new CustomEvent( "done" , { bubbles: true , detail: made } ) );
			} catch ( error ) {
				if ( stop.signal.aborted ) return row.remove();
				const again = button( word( "try_again" ) , "btn-outline-secondary btn-sm" , () => { row.remove(); this.#put( file ); } );
				const leave = button( word( "close" ) , "btn-outline-secondary btn-sm" , () => row.remove() );
				const problem = make( "span" , "host-file-problem" , error.message );
				row.replaceChildren( make( "span" , "host-file-name" , file.name ) , problem , again , leave );
				announce( `${file.name}: ${error.message}` );
			}
		}
	}

	// A short text at the edge of the window, over everything. show takes the text, and the text
	// and the work of one button if there is one. It goes away by itself, but not while it has
	// the focus or the pointer.
	class HostMessage extends HTMLElement {
		static STAYS = 8000;
		// How long it stays at least after the focus or the pointer has left it.
		static AFTER = 3000;

		#box = null;
		#timer = 0;
		#end = 0;

		show( text , { button: name , run } = {} ) {
			this.#box?.remove();
			clearTimeout( this.#timer );
			const box = make( "div" , "host-message" , make( "span" , "" , text ) );
			this.#box = box;
			if ( name ) box.append( button( name , "btn-outline-secondary btn-sm" , () => { this.close(); run?.(); } ) );
			box.popover = "manual";
			// Beside an open dialog nothing can be pressed, so then it is in there.
			const dialog = [ ...document.querySelectorAll( "dialog:modal" ) ].at( -1 );
			( dialog ?? this ).append( box );
			box.showPopover();
			dialog?.addEventListener( "close" , () => {
				if ( this.#box !== box ) return;
				this.append( box );
				box.showPopover();
			} , { once: true } );
			this.#end = Date.now() + HostMessage.STAYS;
			const wait = () => {
				clearTimeout( this.#timer );
				this.#timer = setTimeout( () => this.close() , Math.max( this.#end - Date.now() , 0 ) );
			};
			const hold = () => clearTimeout( this.#timer );
			const leave = () => {
				if ( box.matches( ":hover" ) || box.contains( document.activeElement ) ) return;
				this.#end = Math.max( this.#end , Date.now() + HostMessage.AFTER );
				wait();
			};
			for ( const event of [ "pointerenter" , "focusin" ] ) box.addEventListener( event , hold );
			for ( const event of [ "pointerleave" , "focusout" ] ) box.addEventListener( event , () => setTimeout( leave ) );
			wait();
			announce( text );
		}

		close() {
			clearTimeout( this.#timer );
			this.#box?.remove();
			this.#box = null;
		}
	}

	// What a place shows while it has nothing to show. The attribute state is loading, empty or
	// error, and without one everything in it is there as usual. An element in it with
	// data-state is for that state, in place of the host's own words. Try again sends the event
	// retry.
	class HostState extends Piece {
		static observedAttributes = [ "state" ];
		static STATES = [ "loading" , "empty" , "error" ];
		#text = "";

		get state() {
			const state = this.getAttribute( "state" );
			return HostState.STATES.includes( state ) ? state : "";
		}

		set state( state ) {
			this.#text = "";
			if ( state ) this.setAttribute( "state" , state ); else this.removeAttribute( "state" );
		}

		// fail shows what went wrong.
		fail( error ) {
			this.state = "error";
			this.#text = error?.message ?? String( error ?? "" );
			this.#draw();
		}

		attributeChangedCallback() {
			if ( this.isStarted ) this.#draw();
		}

		start() {
			this.#draw();
		}

		#draw() {
			const { state } = this;
			this.querySelector( ":scope > .host-state" )?.remove();
			this.setAttribute( "aria-busy" , String( state === "loading" ) );
			for ( const part of this.children ) part.classList.toggle( "host-state-away" , ( part.dataset.state ?? "" ) !== state );
			const own = [ ...this.children ].some( ( part ) => part.dataset.state === state );
			if ( !state || own && state !== "error" ) return;
			const box = make( "div" , "host-state" );
			if ( state === "loading" ) box.append( make( "span" , "host-state-turns" ) );
			if ( !own ) box.append( make( "p" , "" , this.#text || word( state ) ) );
			if ( state === "error" ) {
				box.append( button( word( "try_again" ) , "btn-outline-secondary" , () => this.dispatchEvent( new Event( "retry" , { bubbles: true } ) ) ) );
				announce( own ? this.querySelector( ":scope > [data-state=error]" ).textContent : this.#text || word( state ) );
			}
			this.append( box );
		}
	}

	// A field to pick people and groups by their names. value has those that are picked, each with
	// kind, id and name, and it sends the event change. The attribute label is what stands over it.
	// With only="people" there are no groups. In find a page can have a function of its own that
	// gives those that fit a text.
	class HostPeople extends Piece {
		static WAIT = 150;

		#value = [];
		#input = null;
		#picked = null;
		#found = null;
		#asked = 0;
		#timer = 0;

		get value() {
			return this.#value;
		}

		set value( value ) {
			this.#value = [ ...value ];
			if ( this.isStarted ) this.#draw();
		}

		start() {
			const label = make( "label" , "form-label" , this.getAttribute( "label" ) ?? word( "people" ) );
			this.#input = make( "input" , "form-control" );
			Object.assign( this.#input , { type: "search" , autocomplete: "off" , spellcheck: false } );
			label.htmlFor = idOf( this.#input );
			this.#picked = make( "div" , "host-people-picked" );
			this.#found = make( "div" , "host-people-found" );
			this.#found.setAttribute( "role" , "group" );
			this.#found.setAttribute( "aria-label" , word( "people_found" ) );
			this.append( label , this.#picked , this.#input , this.#found );
			for ( const event of [ "input" , "focus" ] ) {
				this.#input.addEventListener( event , () => {
					clearTimeout( this.#timer );
					this.#timer = setTimeout( () => this.#look() , event === "focus" ? 0 : HostPeople.WAIT );
				});
			}
			this.addEventListener( "keydown" , ( event ) => this.#press( event ) );
			this.#draw();
		}

		// press goes through what was found with the arrows. Escape closes only that.
		#press( event ) {
			const all = [ this.#input , ...this.#found.children ];
			const at = all.indexOf( document.activeElement );
			const step = { ArrowDown: 1 , ArrowUp: -1 }[ event.key ];
			if ( step && at !== -1 && all.length > 1 ) {
				event.preventDefault();
				all[ Math.min( Math.max( at + step , 0 ) , all.length - 1 ) ].focus();
			} else if ( event.key === "Enter" && at === 0 ) {
				event.preventDefault();
				all[ 1 ]?.click();
			} else if ( event.key === "Escape" && this.#found.children.length > 0 ) {
				event.preventDefault();
				event.stopPropagation();
				this.#close();
				this.#input.focus();
			}
		}

		#close() {
			this.#asked++;
			this.#found.replaceChildren();
		}

		async #look() {
			const asked = ++this.#asked;
			const text = this.#input.value.trim();
			const find = this.find ?? ( ( text ) => host.people.find( text ) );
			let found;
			try { found = await find( text ); } catch ( error ) {
				if ( asked === this.#asked ) this.#found.replaceChildren( make( "p" , "host-people-none" , error.message ) );
				return;
			}
			if ( asked !== this.#asked ) return;
			const had = new Set( this.#value.map( ( { id } ) => id ) );
			const left = found.filter( ( { id , kind } ) => !had.has( id ) && ( kind === "person" || this.getAttribute( "only" ) !== "people" ) );
			const rows = left.map( ( one ) => {
				const row = button( "" , "host-people-one" , () => this.#pick( one ) );
				row.append( icon( one.kind === "group" ? "people" : "person" ) , make( "span" , "" , one.name ) );
				return row;
			});
			this.#found.replaceChildren( ...rows );
			if ( rows.length === 0 ) this.#found.append( make( "p" , "host-people-none" , word( "people_none" ) ) );
		}

		#pick( { kind , id , name } ) {
			this.#value = [ ...this.#value , { kind , id , name } ];
			this.#input.value = "";
			this.#close();
			this.#draw();
			this.#input.focus();
			clearTimeout( this.#timer );
			announce( name );
			this.dispatchEvent( new Event( "change" , { bubbles: true } ) );
		}

		#draw() {
			this.#picked.replaceChildren( ...this.#value.map( ( one ) => {
				const off = button( "" , "btn-outline-secondary btn-sm" , () => {
					this.#value = this.#value.filter( ( { id } ) => id !== one.id );
					this.#draw();
					this.#input.focus();
					this.dispatchEvent( new Event( "change" , { bubbles: true } ) );
				});
				off.append( make( "span" , "" , one.name ) , icon( "x-lg" ) );
				off.setAttribute( "aria-label" , word( "people_off" , { name: one.name } ) );
				return off;
			}));
		}
	}

	// facesOf gives the first letter of each name, for the first few of them.
	function facesOf( people , most ) {
		const faces = people.slice( 0 , most ).map( ( { name , group } ) => {
			const face = make( "span" , "host-face" , group ? icon( "people" ) : [ ...name.trim() ][ 0 ]?.toUpperCase() ?? "?" );
			face.setAttribute( "aria-hidden" , "true" );
			return face;
		});
		if ( people.length > faces.length ) faces.push( make( "span" , "host-face" , `+${people.length - faces.length}` ) );
		return faces;
	}

	// A button that shows who has a doc, and opens the host's screen of that. The attributes
	// collection and doc say which one. It sends the event change when the screen is closed again.
	class HostShare extends Piece {
		static FACES = 4;
		static observedAttributes = [ "collection" , "doc" ];

		#button = null;
		#asked = 0;
		#stop = null;

		attributeChangedCallback() {
			if ( this.isStarted ) this.refresh();
		}

		connectedCallback() {
			super.connectedCallback();
			this.#stop ??= host.on( "access" , ( collection ) => { if ( this.isStarted && collection === this.getAttribute( "collection" ) ) this.refresh(); } );
		}

		disconnectedCallback() {
			this.#stop?.();
			this.#stop = null;
		}

		start() {
			this.#button = button( "" , "btn-outline-secondary host-share" , () => this.#open() );
			this.append( this.#button );
			this.#draw( [] );
			this.refresh();
		}

		// refresh looks again who has the doc.
		async refresh() {
			const [ collection , doc , asked ] = [ this.getAttribute( "collection" ) , this.getAttribute( "doc" ) , ++this.#asked ];
			this.hidden = !doc;
			if ( !doc ) return;
			// Without an answer it is a plain button, and the screen says what is wrong.
			const { members } = await host.docs.access( collection , doc ).catch( () => ( { members: [] } ) );
			if ( asked === this.#asked ) this.#draw( members );
		}

		async #open() {
			this.#button.disabled = true;
			try {
				await host.share( this.getAttribute( "collection" ) , this.getAttribute( "doc" ) );
			} catch ( error ) {
				await host.say( error.message ).catch( () => {} );
			} finally {
				this.#button.disabled = false;
			}
			await this.refresh();
			this.dispatchEvent( new Event( "change" , { bubbles: true } ) );
		}

		#draw( members ) {
			const others = members.filter( ( { account } ) => account !== host.me?.id );
			const faces = facesOf( others , HostShare.FACES );
			this.#button.replaceChildren( ...faces.length > 0 ? faces : [ icon( "person-plus" ) ] , make( "span" , "" , word( "share" ) ) );
			const names = others.map( ( { name } ) => name );
			if ( names.length > 0 ) this.#button.title = word( "shared_with" , { names: new Intl.ListFormat( [] ).format( names ) } ); else this.#button.removeAttribute( "title" );
		}
	}

	// Who else has a doc open now, with collection and doc, or a group, with group.
	class HostHere extends Piece {
		static FACES = 5;
		static observedAttributes = [ "collection" , "doc" , "group" ];

		#stop = null;

		attributeChangedCallback() {
			if ( this.isStarted ) this.#listen();
		}

		connectedCallback() {
			super.connectedCallback();
			if ( this.isStarted ) this.#listen();
		}

		start() {
			this.classList.add( "host-here" );
			this.#listen();
		}

		disconnectedCallback() {
			this.#stop?.();
			this.#stop = null;
		}

		#listen() {
			this.disconnectedCallback();
			this.#draw( [] );
			const [ collection , id , group ] = [ "collection" , "doc" , "group" ].map( ( name ) => this.getAttribute( name ) );
			// Somebody with a link sees nobody, and nobody sees them.
			if ( host.link || !group && !( collection && id ) ) return;
			this.#stop = host.here( group ? { group } : { collection , id } , ( people ) => this.#draw( people ) );
		}

		#draw( people ) {
			const others = people.filter( ( { account } ) => account !== host.me?.id );
			this.hidden = others.length === 0;
			const names = word( "here" , { names: new Intl.ListFormat( [] ).format( others.map( ( { name } ) => name ) ) } );
			this.title = names;
			this.replaceChildren( ...facesOf( others , HostHere.FACES ) , ...others.length > 0 ? [ make( "span" , "visually-hidden" , names ) ] : [] );
		}
	}

	const PIECES = {
		// The field looks for what is in this one.
		"host-date": HostDate,
		"host-dialog": HostDialog,
		"host-field": HostField,
		"host-file": HostFile,
		"host-list": HostList,
		"host-menu": HostMenu,
		"host-here": HostHere,
		"host-message": HostMessage,
		"host-panel": HostPanel,
		"host-people": HostPeople,
		"host-share": HostShare,
		"host-state": HostState,
		"host-tabs": HostTabs,
	};
	for ( const [ name , piece ] of Object.entries( PIECES ) ) customElements.define( name , piece );
})();
