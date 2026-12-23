// The library for pages. It makes one global, host. A page has no key and no
// address to send to: everything goes through one private channel to the shell
// around it, which answers.
const host = ( () => {
     class HostError extends Error {
          constructor( { status , error } ) {
               super( error.message );
               this.name = "HostError";
               this.status = status;
               this.code = error.code;
               this.source = error.source;
               this.details = error.details ?? {};
               this.retryAfter = error.retry_after ?? 0;
          }
     }

     const waiting = new Map();
     const listeners = { view: new Set() };
     let port = null;
     let texts = {};
     let lastId = 0;
     let finishStart;

     // crypto.randomUUID is missing on a plain HTTP address.
     function newId() {
          const bytes = crypto.getRandomValues( new Uint8Array( 16 ) );
          bytes[ 6 ] = bytes[ 6 ] & 0x0f | 0x40;
          bytes[ 8 ] = bytes[ 8 ] & 0x3f | 0x80;
          const hex = Array.from( bytes , ( byte ) => byte.toString( 16 ).padStart( 2 , "0" ) ).join( "" );
          return hex.replace( /^(.{8})(.{4})(.{4})(.{4})/ , "$1-$2-$3-$4-" );
     }

     // Only the first start message of the shell counts.
     function hear( event ) {
          if ( port || event.source !== window.parent || event.data?.host !== "start" || !event.ports[ 0 ] ) return;
          removeEventListener( "message" , hear );
          const { view , text , me , app , instance } = event.data;
          texts = text;
          Object.assign( library , { view , me , app , instance } );
          port = event.ports[ 0 ];
          port.onmessage = ( { data } ) => take( data );
          fillAll();
          finishStart();
     }

     function take( message ) {
          if ( message.event === "view" ) {
               library.view = message.view;
               for ( const listener of listeners.view ) {
                    // One that fails does not keep the others from hearing it.
                    try { listener( message.view ); } catch ( error ) { reportError( error ); }
               }
               return;
          }
          const one = waiting.get( message.id );
          if ( !one ) return;
          waiting.delete( message.id );
          if ( message.error ) one.reject( new HostError( message ) );
          else one.resolve( "job" in message ? { job: message.job } : message.result );
     }

     async function send( verb , input = {} ) {
          await library.ready;
          const id = ++lastId;
          return new Promise( ( resolve , reject ) => {
               try {
                    port.postMessage( { id , verb , input , action_id: newId() } );
               } catch {
                    const error = { code: "bad_request" , message: "This cannot be written as JSON." , source: "browser" };
                    return reject( new HostError( { status: 400 , error } ) );
               }
               waiting.set( id , { resolve , reject } );
          } );
     }

     // fill puts the text into an element that names one. A text that is missing or
     // empty hides its element.
     function fill( element ) {
          const text = library.text( element.dataset.i18n );
          if ( element.textContent !== text ) element.textContent = text;
          element.hidden = text === "";
     }

     // fillAll does that for every element there is and every one that comes later.
     function fillAll() {
          const within = ( node ) => {
               if ( node.nodeType === Node.ELEMENT_NODE && node.matches( "[data-i18n]" ) ) fill( node );
               node.querySelectorAll?.( "[data-i18n]" ).forEach( fill );
          };
          within( document );
          new MutationObserver( ( changes ) => {
               for ( const change of changes ) {
                    if ( change.type === "childList" ) change.addedNodes.forEach( within );
                    else if ( change.target.matches( "[data-i18n]" ) ) fill( change.target );
               }
          } ).observe( document , { subtree: true , childList: true , attributeFilter: [ "data-i18n" ] } );
     }

     const library = {
          // From the shell, once ready is done.
          view: "/",
          me: null,
          app: null,
          instance: null,

          ready: new Promise( ( resolve ) => { finishStart = resolve; } ),

          Error: HostError,

          // send uses any verb, for those that have no function here.
          send,

          // options can have base_revision wherever a doc that is there is changed, id in
          // create, and create in set and replace, which makes the doc if there is none.
          docs: {
               get: ( collection , id ) => send( "docs.get" , Array.isArray( id ) ? { collection , ids: id } : { collection , id } ),
               create: ( collection , data , options ) => send( "docs.create" , { ...options , collection , data } ),
               set: ( collection , id , fields , options ) => send( "docs.set" , { ...options , collection , id , fields } ),
               replace: ( collection , id , data , options ) => send( "docs.replace" , { ...options , collection , id , data } ),
               remove: ( collection , id , fields , options ) => send( "docs.remove" , { ...options , collection , id , fields } ),
               delete: ( collection , id , options ) => send( "docs.delete" , { ...options , collection , id } ),
               batch: async ( changes ) => ( await send( "docs.batch" , { changes } ) ).results,

               // list gives every doc of a collection.
               async list( collection ) {
                    const docs = [];
                    let cursor;
                    do {
                         const part = await send( "docs.list" , cursor ? { collection , cursor , limit: 500 } : { collection , limit: 500 } );
                         docs.push( ...part.items );
                         cursor = part.next;
                    } while ( cursor );
                    return docs;
               },
          },

          call: ( lambda , input = {} ) => send( "lambdas.call" , { lambda , input } ),

          // go moves to another view of this page. With replace, back does not lead to
          // the one before it. With back, it undoes the step that led here from that
          // view, or replaces the address if there was none, such as in a new tab.
          async go( view , { replace = false , back = false } = {} ) {
               ( { view: library.view } = await send( "page.go" , { view , replace , back } ) );
          },

          // on calls a function when something happens. The one event is view: back or
          // forward led to another view. It gives a function that ends it.
          on( event , listener ) {
               const all = Object.hasOwn( listeners , event ) ? listeners[ event ] : null;
               if ( !all ) throw new TypeError( `There is no event ${event}.` );
               all.add( listener );
               return () => { all.delete( listener ); };
          },

          // text gives a text of language.yaml, with each {name} in it replaced from
          // values.
          text( name , values = {} ) {
               const text = Object.hasOwn( texts , name ) ? texts[ name ] : "";
               return text.replace( /\{([a-z_]+)\}/g , ( whole , key ) => values[ key ] ?? whole );
          },
     };

     addEventListener( "message" , hear );
     window.parent.postMessage( { host: "ready" } , "*" );
     return library;
} )();
