// The only file in the browser that sends anything to the host's API.

class HostError extends Error {
     constructor( status , error ) {
          super( error.message );
          this.status = status;
          this.code = error.code;
          this.source = error.source;
          this.details = error.details ?? {};
          this.retryAfter = error.retry_after ?? 0;
     }
}

const Transport = {
     // The CSRF token of this session, from session.me.
     csrf: "",

     // send uses a verb and gives its result, or throws a HostError.
     async send( verb , input = {} ) {
          const request = { verb , input };
          if ( this.csrf ) request.csrf = this.csrf;
          const envelope = await this.ask( request );
          if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
          return envelope.result;
     },

     // ask sends a request and always gives an envelope. When the host did not
     // answer, it is one made here.
     async ask( request ) {
          request = { ...request , request_id: this.newId() };
          let body;
          try {
               body = JSON.stringify( request );
          } catch {
               return this.failed( 400 , "bad_request" , "This cannot be written as JSON." );
          }
          let answer , envelope;
          try {
               answer = await fetch( "/_host/api" , {
                    method: "POST",
                    headers: { "Content-Type": "application/json" },
                    body,
               } );
          } catch {
               return this.failed( 0 , "offline" , Text.get( "errors.offline" ) , { source: "browser" } );
          }
          try { envelope = await answer.json(); } catch { envelope = null; }
          if ( this.isEnvelope( envelope ) ) return envelope;
          return this.failed( answer.status , "unreachable" , Text.get( "errors.unreachable" ) , { source: "browser" } );
     },

     // Anything else did not come from the host, such as a page from Cloudflare.
     isEnvelope( value ) {
          if ( typeof value !== "object" || value === null || Array.isArray( value ) ) return false;
          const parts = [ "result" , "job" , "error" ].filter( ( name ) => name in value );
          return typeof value.status === "number" && typeof value.request_id === "string" && parts.length === 1;
     },

     // failed makes the envelope of an error that the shell answers with itself.
     failed( status , code , message , more = {} ) {
          return { status , request_id: this.newId() , error: { code , message , source: "host" , ...more } };
     },

     // crypto.randomUUID is missing on a plain HTTP address.
     newId() {
          const bytes = crypto.getRandomValues( new Uint8Array( 16 ) );
          bytes[ 6 ] = bytes[ 6 ] & 0x0f | 0x40;
          bytes[ 8 ] = bytes[ 8 ] & 0x3f | 0x80;
          const hex = Array.from( bytes , ( byte ) => byte.toString( 16 ).padStart( 2 , "0" ) ).join( "" );
          return hex.replace( /^(.{8})(.{4})(.{4})(.{4})/ , "$1-$2-$3-$4-" );
     },
};
