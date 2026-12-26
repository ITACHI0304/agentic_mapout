mod common;
use common::project;

#[track_caller]
fn check(src: &str, wants: &[&str]) -> String {
    let out = project(src).engine().surface(1500).unwrap();
    for s in wants {
        assert!(out.contains(s), "missing {s} in {out}");
    }
    assert!(!out.contains("trap"), "{out}");
    out
}

#[test]
fn javascript() {
    check(
        r#"=== api.ts
import express from 'express'
import fastify from 'fastify'
const app = express()
const router = express.Router()
app.use('/v1', router)
router.get('/users', list)
const server = fastify()
server.post('/orders', create)
server.listen({port: process.env.PORT, host:'::'})
app.listen(3000,'localhost')
axios.get('/trap', fake)
cache.get('/trap', fake)
const v = import.meta.env.MODE
const s = process.env["JWT"]
=== node.js
require("http").createServer(fn).listen(4567)
const app = require('express')()
app.get('/ok', ok)
"#,
        &[
            "api.ts:6",
            "GET /v1/users -> list",
            "POST /orders -> create",
            "public [::]:PORT",
            "local localhost:3000",
            "MODE",
            "JWT",
            "4567",
            "GET /ok",
        ],
    );
}

#[test]
fn python() {
    check(
        r#"=== app.py
from fastapi import FastAPI
from flask import Flask, Blueprint
from endpoints import routes
api = FastAPI()
api.include_router(routes, prefix='/v2')
app = Flask(__name__)
bp = Blueprint("bp", __name__)
app.register_blueprint(bp, url_prefix="/admin")
@bp.route('/login', methods=['POST','PUT'])
def login(): pass
@cache.get('/trap')
def fake(): pass
app.run(port=5050)
uvicorn.run(api, host="0.0.0.0", port=port)
s = socket.socket()
s.bind(('127.0.0.1', 8040))
=== endpoints.py
from fastapi import APIRouter
routes = APIRouter(prefix="/items")
@routes.get('/{id}')
async def detail(id): pass
"#,
        &[
            "GET /v2/items/{id} -> detail",
            "POST /admin/login -> login",
            "PUT /admin/login",
            "local 127.0.0.1:5050",
            "public 0.0.0.0:port",
            "local 127.0.0.1:8040",
        ],
    );
}

#[test]
fn django() {
    check(
        r#"=== urls.py
from django.urls import path, include
urlpatterns = [path("api/", include("shop.urls"))]
=== shop/urls.py
from django.urls import path
urlpatterns = [path("cart/", views.cart)]
=== unrelated.py
path("/trap", bogus)
"#,
        &["ANY /api/cart/ -> views.cart"],
    );
}

#[test]
fn go() {
    check(
        r#"=== main.go
package main
import ("net/http"; "net"; "github.com/gin-gonic/gin")
func main(){
 r := gin.Default()
 v := r.Group("/v1")
 v.GET("/x", getX)
 r.Run(":9010")
 http.HandleFunc("POST /upload", upload)
 mux := http.NewServeMux()
 mux.HandleFunc("/health", healthy)
 http.ListenAndServe(":8080", mux)
 net.Listen("tcp","[::1]:9090")
 cache.GET("/trap", fake)
 cache.HandleFunc("/trap", fake)
}
"#,
        &[
            "GET /v1/x -> getX",
            "POST /upload -> upload",
            "ANY /health -> healthy",
            "public :8080",
            "local [::1]:9090",
            "9010",
        ],
    );
}

#[test]
fn rust() {
    check(
        r#"=== api.rs
use axum::{Router, routing::get};
fn serve(){
 let sub = Router::new().route("/users", get(users).post(create));
 let app = Router::new().nest("/api", sub);
 cache.route("/trap", get(fake));
 TcpListener::bind(("0.0.0.0", 8010));
 TcpListener::bind("[::1]:8042");
}
=== actix.rs
use actix_web::{get, web, App};
#[get("/hello")]
async fn hello() {}
fn start(){App::new().route("/write",web::post().to(write));}
=== fake.rs
#[get("/trap")]
fn fake(){}
"#,
        &[
            "GET /api/users -> users",
            "POST /api/users -> create",
            "GET /hello -> hello",
            "POST /write -> write",
            "public 0.0.0.0:8010",
            "local [::1]:8042",
        ],
    );
}

#[test]
fn java() {
    check(
        r#"=== Users.java
import org.springframework.web.bind.annotation.*;
@RequestMapping("/api")
class Users {
 @GetMapping(path="/users")
 String users(){return "";}
 @RequestMapping(value="/x",method=RequestMethod.DELETE)
 void remove(){new ServerSocket(8082); cache.get("/trap");}
}
=== Fake.java
class Fake { @GetMapping("/trap") void fake(){} }
=== application.properties
server.port=8091
=== config/application.yml
server:
  port: ${HTTP_PORT:9090}
"#,
        &[
            "GET /api/users -> users",
            "DELETE /api/x -> remove",
            "public :8082",
            "8091",
            "HTTP_PORT",
        ],
    );
}

#[test]
fn containers() {
    let out = check(
        r#"=== Dockerfile
ARG PORT=8020
ENV WEB=$PORT
EXPOSE $WEB 1000-1003/udp
=== compose.yaml
services:
  web:
    ports:
      - '127.0.0.1:8081:80'
      - "9000-9003:9000-9003/udp"
      - target: 443
        host_ip: "::1"
        published: "8443"
      - "${HOST_PORT:-8080}:80"
      - !bad trap
    environment:
      - trap=abc
"#,
        &[
            "8020",
            "1000-1003/udp",
            "local 127.0.0.1:8081",
            "public 9000-9003",
            "local [::1]:8443",
            "HOST_PORT",
            "could not be fully read",
        ],
    );
    assert!(out.find("public") < out.find("local"));
}

#[test]
fn names_only() {
    let p = project(
        r#"=== .env
export DB_URL='planted-private-value'
BIG="one
trap=planted-private-value
two"
=== .env.example
EXAMPLE=planted-private-value
=== app.py
import os
db = os.environ["DB_URL"]
x = os.getenv("PY_KEY", "planted-private-value")
=== server.js
const x = process.env.EXAMPLE || "planted-private-value"
=== main.go
package main
func main(){os.Getenv("GO_KEY");os.LookupEnv("GO_MORE")}
=== lib.rs
fn f(){std::env::var("RS_KEY"); env!("RS_BUILD");}
=== App.java
class App { void f(){System.getenv("JAVA_KEY");} }
=== Dockerfile
ENV KEY=planted-private-value
"#,
    );
    let mut engine = p.engine();
    let out = engine.surface(800).unwrap();
    for key in [
        "DB_URL",
        "EXAMPLE",
        "BIG",
        "PY_KEY",
        "GO_KEY",
        "GO_MORE",
        "RS_KEY",
        "RS_BUILD",
        "JAVA_KEY",
        "not in .env",
    ] {
        assert!(out.contains(key), "{out}");
    }
    assert!(!out.contains("trap"));
    let secret = b"planted-private-value";
    for data in [
        out.into_bytes(),
        std::fs::read(p.root().join(".mapout/index.bin")).unwrap(),
    ] {
        assert!(!data.windows(secret.len()).any(|w| w == secret));
    }
    p.write(".env", "NEW_KEY=foo");
    assert!(engine.surface(800).unwrap().contains("NEW_KEY"));
}

#[test]
fn budget_and_uncertainty() {
    let p = project(
        "=== a.js\nconst app=require('express')();const sub=express.Router();app.use(prefix, sub);sub.get('/x', h);app.listen(9000);process.env.KEY;\n=== tests/a.js\nconst app=require('express')();app.get('/test',h);",
    );
    let mut e = p.engine();
    let out = e.surface(800).unwrap();
    assert!(
        out.contains("/x?") && out.find("/x?") < out.find("/test"),
        "{out}"
    );
    assert!(!out.contains("missing"));
    p.write(
        "many.js",
        "const app=require('express')();\n".to_owned()
            + &(0..100)
                .map(|i| format!("app.get('/long/{i}',h);process.env.KEY{i};app.listen({i});\n"))
                .collect::<String>(),
    );
    for limit in [50, 80, 200] {
        let out = e.surface(limit).unwrap();
        assert_eq!(out, e.surface(limit).unwrap());
        assert!(mapout::render::tokens(&out) <= limit);
        for s in ["ports", "routes", "env", "+"] {
            assert!(out.contains(s), "{out}");
        }
        assert!(out.matches("many.js").count() <= 3);
    }
    assert_eq!(
        project("").engine().surface(800).unwrap().lines().count(),
        1
    );
}

#[test]
fn safe_reads() {
    let p = project("=== .env\nOK=x");
    p.write(
        "Dockerfile",
        "EXPOSE 9876\n".to_owned() + &" ".repeat(1_000_000),
    );
    #[cfg(unix)]
    let outside = project("=== .env\nTRAP=x");
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.root().join(".env"), p.root().join(".env.link")).unwrap();
    let out = p.engine().surface(800).unwrap();
    assert!(
        !out.contains("TRAP") && !out.contains("9876") && out.contains("OK"),
        "{out}"
    );
}

#[test]
fn chained_and_imported_routes() {
    check(
        r#"=== main.js
const express = require("express")
const app = express()
const child = require("./child")
app.use("/v1", child)
app.route("/health").get(health).post(update)
function unrelated(app){app.get("/trap", nope)}
=== child.js
const {Router} = require("express")
const routes = Router()
routes.delete("/item", remove)
module.exports = routes
=== server.ts
import Fastify from 'fastify'
const fast = Fastify()
fast.listen({port:3001})
fast.route({method:"PATCH",url:"/edit",handler:edit})
=== api.py
from django.urls import path
cache.path("/trap", fake)
"#,
        &[
            "GET /health -> health",
            "POST /health -> update",
            "DELETE /v1/item -> remove",
            "PATCH /edit -> edit",
            "local localhost:3001",
        ],
    );
}

#[test]
fn bind_defaults_and_variables() {
    check(
        r#"=== http.js
const express = require("express")
const app = express()
app.listen({port:process.env["WEB_PORT"]})
=== run.py
from flask import Flask
app = Flask(__name__)
app.run()
uvicorn.run(app, port=int(os.getenv("API_PORT", "1234")))
=== main.go
package main
import "net/http"
func f(){http.ListenAndServe(":" + port,nil)}
=== server.rs
fn main(){TcpListener::bind(("::", port));}
=== application-test.properties
server.port=9008
server.address=127.0.0.1
=== Server.java
class Server { void open(){new ServerSocket(port, 50, InetAddress.getByName("127.0.0.1"));}}
"#,
        &[
            "public :WEB_PORT",
            "local 127.0.0.1:5000",
            "local 127.0.0.1:API_PORT",
            "public :port",
            "public [::]:port",
            "local 127.0.0.1:9008",
            "local 127.0.0.1:port",
        ],
    );
}

#[test]
fn nested_routes_and_lookalikes() {
    check(
        r#"=== lib.rs
use axum::{Router,routing::get};
fn start(){
 let app = Router::new().nest("/api", Router::new().route("/inner", get(inner)));
 let cache = cache::Router::new();
 cache.route("/trap",get(fake));
}
=== other.rs
use other::get;
use actix_web::web;
#[get("/trap")]
fn fake(){}
=== conf.py
from flask import Flask, Blueprint
app=Flask(__name__)
bp=Blueprint('bp',__name__,url_prefix='/one')
app.register_blueprint(bp,url_prefix='/two')
@bp.get('/hi')
def hi(): pass
"#,
        &["GET /api/inner -> inner", "GET /two/hi -> hi"],
    );
}

#[test]
fn ignored_env_and_multiple_mounts() {
    let p = project(
        r#"=== .gitignore
.env*
=== .env
KEY=private-fixture
=== api/.env.local
SECOND=private-fixture
=== app.js
const express = require('express')
const app = express()
const child = express.Router()
child.get('/users', list)
app.use('/one', child)
app.use('/two', child)
const key = process.env.KEY
const second = process.env.SECOND
const third = process.env.THIRD
"#,
    );
    let out = p.engine().surface(500).unwrap();
    assert!(
        out.contains("GET /one/users") && out.contains("GET /two/users"),
        "{out}"
    );
    assert!(
        out.contains("THIRD (not in .env)") && out.matches("(not in .env)").count() == 1,
        "{out}"
    );
    assert!(!out.contains("private-fixture"));
}

#[test]
fn more_container_forms() {
    let out = check(
        r#"=== docker-compose.yml
services:
  app:
    ports: ["[::]:8888:88", 'localhost:8889:89/tcp', "8000"]
  db:
    ports:
      - published: 5000-5005
        protocol: udp
        target: 4000-4005
      - "bad:123"
    environment:
      ports:
        - 9999:9999
=== Dockerfile.web
ARG PORT=8081
EXPOSE ${PORT}/udp \
  8123
"#,
        &[
            "public [::]:8888:88",
            "local localhost:8889:89/tcp",
            "public random:8000",
            "public 5000-5005:4000-4005/udp",
            "could not be fully read",
            "8081/udp",
            "8123",
        ],
    );
    assert!(!out.contains("9999"), "{out}");
}

#[test]
fn inline_require_and_actix_resource() {
    check(
        r#"=== main.js
const express = require("express")
const app = express()
app.use("/blog", require("./blog"))
app.listen({port, host:"::1"})
=== blog.js
const posts = require("express").Router()
posts.get("/posts", list)
module.exports = posts
=== lib.rs
use actix_web::{route,web,App};
#[route("/status", method="HEAD")]
fn status(){}
fn build(){App::new().service(web::resource("/save").route(web::put().to(save)));}
"#,
        &[
            "GET /blog/posts -> list",
            "local [::1]:port",
            "HEAD /status -> status",
            "PUT /save -> save",
        ],
    );
}

#[test]
fn spring_documents_and_structured_sockets() {
    check(
        r#"=== application.yml
server:
  ssl:
    port: 9876
  port: 7000
---
server:
  address: localhost
  port: 7100
=== app.rs
fn f(){TcpListener::bind(([0, 0, 0, 0], port));}
=== main.go
package main
import "net"
func f(){net.Listen("tcp",net.JoinHostPort("localhost",port))}
"#,
        &[
            "public :7000",
            "8 local localhost:7100",
            "public 0.0.0.0:port",
            "local localhost:port",
        ],
    )
    .lines()
    .for_each(|line| assert!(!line.contains("9876")));
}

#[test]
fn unrelated_bind_and_listen_are_not_ports() {
    let out = check("=== a.py\nsignature.bind(request)\n", &[]);
    assert!(!out.contains("request"), "{out}");
}

#[test]
fn socket_constructor_and_aliased_http_package() {
    check(
        r#"=== sockets.py
import socket as net
def run():
    listener=net.socket()
    listener.bind(("127.0.0.1", 8989))
=== service.js
const s = require("http").createServer(handler)
s.listen(8787)
=== main.go
package main
import web "net/http"
func main(){web.HandleFunc("POST /send", send)}
"#,
        &["8989", "8787", "POST /send -> send"],
    );
}

#[test]
fn multiline_keys() {
    let out = check(
        r#"=== .env
A='x\'
B="hello
trap=
dGhpcy==
end"
C=-----BEGIN PRIVATE KEY-----
trap=
-----END PRIVATE KEY-----
D='-----BEGIN CERTIFICATE-----
trap=
-----END CERTIFICATE-----'
INVALID==
SAFE=ok
OPEN="oops
trap=x
"#,
        &["SAFE", "could not be fully read"],
    );
    assert!(!out.contains("dGhpcy") && !out.contains("INVALID"), "{out}");
}

#[test]
fn fallback_bytes() {
    let p = project(
        r#"=== app.py
from os import getenv
X = getenv("X", "correcthorsebattery")
def load(v=getenv("V", "fallbackpython")): pass
=== app.ts
const z = Deno.env.get("Z") || "fallbackdeno"
const b = Bun.env.K ?? "fallbackbun"
=== app.rs
static A:String=env::var("A").unwrap_or("fallbackrust".into());
=== main.go
package main
var Y = lookup("Y","fallbackgo")
=== App.java
class App {
 @Value("${S:fallbackvalue}") String s;
 String t = System.getenv().getOrDefault("T","fallbackjava");
}
"#,
    );
    let mut e = p.engine();
    let map = e.map(None, 3000).unwrap();
    let find = e
        .find(
            "load",
            mapout::FindOptions {
                body: false,
                guesses: false,
                limit: 800,
            },
        )
        .unwrap();
    let idx = std::fs::read(p.root().join(".mapout/index.bin")).unwrap();
    for secret in [
        "correcthorsebattery",
        "fallbackpython",
        "fallbackdeno",
        "fallbackbun",
        "fallbackrust",
        "fallbackgo",
        "fallbackvalue",
        "fallbackjava",
    ] {
        assert!(
            !idx.windows(secret.len()).any(|w| w == secret.as_bytes())
                && !map.contains(secret)
                && !find.contains(secret),
            "{secret} {map} {find}"
        );
    }
}

#[test]
fn uncertain_listeners() {
    let out = check(
        r#"=== server.ts
const app=fastify()
app.listen({port:3000,...opts})
app.listen(3001,process.env.HOST)
history.listen(onChange)
watcher.listen({recursive:true})
app.listen('/tmp/app.sock')
=== app.py
uvicorn.run(app,port=3002,**cfg)
"#,
        &["?:3000", "?:3001", "?:3002", "local socket"],
    );
    assert!(
        !out.contains("public") && !out.contains("local localhost"),
        "{out}"
    );
}

#[test]
fn server_forms() {
    check(
        r#"=== server.go
package main
import "net/http"
func f(){
 r:=gin.Default()
 r.Run()
 r.RunTLS(":8123","a","b")
 s:=&http.Server{Addr:"0.0.0.0:8124"}
}
=== server.rs
fn f(){
 HttpServer::new(factory).bind(("0.0.0.0",8125));
 let addr=SocketAddr::from(([0,0,0,0],8126));
 TcpListener::bind(&addr);
 TcpListener::bind(&"127.0.0.1:8127");
}
=== server.ts
import {serve} from '@hono/node-server'
serve({port:8128})
Bun.serve({port:8129})
Deno.serve({port:8130},fn)
=== server.py
from uvicorn import run
run(app,port=8131)
=== gunicorn.conf.py
bind="0.0.0.0:8132"
=== vite.config.ts
export default defineConfig({server:{port:8133,host:true}})
=== next.config.js
module.exports={port:8134}
=== package.json
{"scripts":{"start":"next start -p 8135","dev":"vite --host 0.0.0.0 --port 8136"}}
=== Dockerfile
CMD ["uvicorn","main:app","--host","0.0.0.0","--port","8137"]
=== compose.yaml
services:
  web:
    command: gunicorn -b 0.0.0.0:8138 app
"#,
        &[
            "public :8080",
            "public :8123",
            "public 0.0.0.0:8124",
            "public 0.0.0.0:8125",
            "public 0.0.0.0:8126",
            "local 127.0.0.1:8127",
            "8128",
            "8129",
            "8130",
            "local 127.0.0.1:8131",
            "public 0.0.0.0:8132",
            "8133",
            "8134",
            "8135",
            "8136",
            "public 0.0.0.0:8137",
            "public 0.0.0.0:8138",
        ],
    );
}

#[test]
fn kube() {
    let out = check(
        r#"=== k8s/resources.yaml
kind: Service
spec:
  type: LoadBalancer
  ports:
    - port: 8201
---
kind: Service
spec:
  type: NodePort
  ports:
  - port: 80
    nodePort: 30202
---
kind: Service
spec:
  externalIPs: [203.0.113.1]
  ports:
  - port: 8203
---
kind: Pod
spec:
  containers:
  - ports:
    - hostPort: 8204
---
kind: Ingress
spec:
  tls:
  - secretName: trap
---
kind: Service
spec:
  type: ClusterIP
  ports:
  - port: 8205
"#,
        &[
            "public 8201",
            "public 30202",
            "public 8203",
            "public 8204",
            "public 80",
            "443",
        ],
    );
    assert!(!out.contains("public 8205"));
}

#[test]
fn compose_forms() {
    check(
        r#"=== compose.yml
services:
  web:
    ports:
      - "${P-8080}:80"
      - "${IP}:8888:80"
      - "127.0.0.1::81"
      - 80:80/UDP
      - {target: 80, published: 8082}
      - "8000"
=== Dockerfile
ENV A=1 \
    B=8181
EXPOSE 80/TCP $B
"#,
        &[
            "public P:80",
            "?:8888:80",
            "local 127.0.0.1:random:81",
            "80:80/udp",
            "8082:80",
            "random:8000",
            "80/tcp",
            "8181",
        ],
    );
}

#[test]
fn more_routes() {
    check(
        r#"=== main.go
package main
func main(){r:=gin.Default();r.Handle("GET","/users",list)}
=== main.py
from flask import Flask
app=Flask(__name__)
@app.route("/hel" "lo",methods=verbs)
def hello(): pass
@app.get(path="/a"+"/b")
def test(): pass
app.add_url_rule('/foo','foo',show,methods=['PUT'])
=== main.ts
const app=express() as Express
app.get('/cast',h)
const fast=fastify()
fast.register(async (api)=>{api.route({method:['GET','POST'],url:'/item',handler:h})},{prefix:'/v1'})
=== main.rs
use actix_web::{web,route};
#[route("/many",method="POST",method="GET")]
fn many(){}
fn start(){web::scope("/scope").route("/sub",web::get().to(sub));}
=== App.java
import org.springframework.web.bind.annotation.*;
class App { @RequestMapping(value="/spring",method={RequestMethod.GET, RequestMethod.POST}) void f(){} }
=== urls.py
from django.urls import path,include
urlpatterns=[path("api/",include(("shop.urls","shop")))]
=== shop/urls.py
from django.urls import re_path
urlpatterns=[re_path(r"^item/$",views.item)]
"#,
        &[
            "GET /users -> list",
            "ANY /hello",
            "GET /a/b",
            "PUT /foo -> show",
            "GET /cast",
            "GET /v1/item",
            "POST /v1/item",
            "GET /many",
            "POST /many",
            "GET /scope/sub",
            "GET /spring",
            "POST /spring",
            "/api/item/",
        ],
    );
}

#[test]
fn mounts_across_files() {
    check(
        r#"=== app.py
from flask import Flask
from bp import bp
app=Flask(__name__)
app.register_blueprint(bp,url_prefix="/new")
=== bp.py
from flask import Blueprint
bp=Blueprint("bp",__name__,url_prefix="/old")
@bp.get("/x")
def f(): pass
=== src/main.rs
use axum::Router;
mod users;
fn main(){let app=Router::new().nest("/api",users::routes());}
=== src/users.rs
use axum::{Router,routing::get};
pub fn routes()->Router {Router::new().route("/list",get(list))}
"#,
        &["GET /new/x", "GET /api/list"],
    );
}

#[test]
fn env_status() {
    let out = check(
        r#"=== .env
DEFINED=1
=== .env.example
REQUIRED=example
=== env.ts
const {DEFINED,REQUIRED,OTHER:alias,OPT='x'}=process.env
const x=Bun.env.BUN_KEY ?? 'x'
Deno.env.get('DENO_KEY') || 'x'
process.env.NODE_ENV
process.env.DEFINED
=== env.py
from os import getenv
x=getenv('PY','x')
=== env.rs
fn f(){env::var_os("RS").unwrap_or_default();}
=== App.java
class App {
 @Value("${SPRING:abc}") String x;
 String t=System.getenv().get("JAVA");
}
"#,
        &[
            "REQUIRED (not in .env)",
            "OTHER (not in .env)",
            "JAVA (not in .env)",
            "DEFINED",
            "OPT",
            "BUN_KEY",
            "DENO_KEY",
            "NODE_ENV",
            "PY",
            "RS",
            "SPRING",
        ],
    );
    assert_eq!(out.matches("not in .env").count(), 3, "{out}");
    assert_eq!(out.matches("DEFINED").count(), 1);
    assert!(out.find("REQUIRED") < out.find("DEFINED"));
    assert!(
        out.lines()
            .any(|l| l.contains("NODE_ENV") && l.contains("OPT")),
        "{out}"
    );
}

#[test]
fn section_counts() {
    let p = project(
        "=== a.js\nconst app=express();app.listen(1);app.listen(2,'localhost')\n=== z.js\nconst app=express();app.listen(3)\n=== .env\nBAD='",
    );
    let mut e = p.engine();
    let out = e.surface(500).unwrap();
    assert!(
        out.find("fully read") < out.find("ports") && out.find(":3") < out.find("local"),
        "{out}"
    );
    p.write(
        "many.js",
        "const app=express();\n".to_owned()
            + &(0..80)
                .map(|i| format!("app.listen({i});app.get('/{i}',h);process.env.K{i};\n"))
                .collect::<String>(),
    );
    let out = e.surface(90).unwrap();
    assert!(out.matches('+').count() >= 3, "{out}");
}

fn index_of(files: &str) -> (String, Vec<u8>) {
    let p = project(files);
    let out = p.engine().surface(3000).unwrap();
    let index = std::fs::read(p.root().join(".mapout/index.bin")).unwrap();
    (out, index)
}

#[test]
fn unusual_env_fallbacks_never_reach_the_index() {
    let (out, index) = index_of(
        r##"=== a.py
from os import getenv as g, environ
import os
A = g("a", "plantedone")
B = os.environ.get("B") or "plantedtwo"
C: str = environ.get("C", "plantedthree")
class Conf:
    key: str = env_or("lower", 'plantedfour')
def f(x=3, k=os.environ.get("K", "plantedfive")): pass
=== b.ts
export function load(k = process.env.K1 || "plantedsix", j = 1) {}
const { K2 = "plantedseven", K3: other = 'plantedeight' } = process.env
const env = process.env
export const K4 = env.K4 ?? `plantednine`
class A { key = import.meta.env.VITE_K || "plantedten" }
=== c.rs
pub fn f<'a>(x: &'a str) {}
const A: &str = match option_env!("OK") { Some(v) => v, None => "plantedeleven" };
static B: LazyLock<String> = LazyLock::new(|| std::env::var("B").unwrap_or_else(|_| r#"planted"twelve"#.into()));
=== D.java
class D {
  @Value("${a.b:plantedthirteen}") private String a;
  static final String T = System.getenv().getOrDefault("T", "plantedfourteen");
}
=== e.go
package e
var K = getEnvOr("K", "plantedfifteen")
"##,
    );
    let text = String::from_utf8_lossy(&index);
    assert!(
        !text.contains("planted") && !out.contains("planted"),
        "{out}"
    );
}

#[test]
fn ordinary_defaults_stay_in_signatures() {
    let (_, index) = index_of(
        "=== a.py\ndef f(mode=\"fast\", environment='prod') -> int: pass\n=== b.ts\nexport function g(kind = 'plain', n = 2): void {}\n",
    );
    let text = String::from_utf8_lossy(&index);
    for want in ["\"fast\"", "'prod') -> int", "'plain', n = 2"] {
        assert!(text.contains(want), "{want}");
    }
}

/// The names that `surface` shows for one `.env` file.
fn env_names(text: &str) -> String {
    let p = project("");
    p.write(".env", text);
    p.engine().surface(500).unwrap()
}

#[test]
fn secrets_over_several_lines_are_not_keys() {
    for (text, shown, warns) in [
        // Bare base64, with padding that looks like an empty assignment.
        ("A=1\nMIIEvQIBADAN\ntrap=\nB=2\n", true, true),
        (
            "A=1\nKEY=MIIEvQ\nTrapQIBADANBgkqhkiG9w0BAQE=\nB=2\n",
            true,
            true,
        ),
        ("A=first\\\ntrap=second\nB=2\n", true, true),
        // The quote closes in the middle of a later assignment.
        (
            "A=\"open\ntrap=1\nC=\"trap\ntrap=2\"\ntrap=3\n",
            false,
            true,
        ),
        ("A='open\nC=''\ntrap=3\n", false, true),
        ("A=\"one\ntrap=1\n\"  # end\nB=2\n", true, false),
        (
            "A=\"-----BEGIN KEY-----\\nx\\n-----END KEY-----\"\nB=2\n",
            true,
            false,
        ),
        ("A=1\r\nB=\"x\"\r\n", true, false),
        ("A=\nB=\n", true, false),
    ] {
        let out = env_names(text);
        assert!(!out.to_lowercase().contains("trap"), "{text:?}: {out}");
        assert!(out.lines().any(|l| l.starts_with('A')), "{text:?}: {out}");
        assert_eq!(
            out.contains(" B") || out.contains("\nB"),
            shown,
            "{text:?}: {out}"
        );
        assert_eq!(out.contains("fully read"), warns, "{text:?}: {out}");
    }
}

#[test]
fn only_real_listeners_with_known_hosts() {
    let out = check(
        r#"=== a.ts
import { Hono } from 'hono'
history.listen(reportChange)
export default (app) => { app.listen({ port: 4001 }) }
app.listen(4002, HOST)
Bun.serve({ port: 4003, hostname: cfg.host })
Deno.serve(handler)
Bun.serve({ fetch })
=== b.py
uvicorn.run(app, uds="/tmp/x")
uvicorn.run(app, *rest)
app.run(host=HOST, port=4004)
=== c.rs
fn f(){ HttpServer::new(x).bind_rustls_0_23(("127.0.0.1", 4005), cfg); HttpServer::new(x).bind(addr)?.bind("0.0.0.0:4006"); }
=== package.json
{"scripts":{"a":"node -p 1","b":"next dev -H 0.0.0.0 -p 4007","c":"vite --port 4008"}}
=== Dockerfile
ENTRYPOINT python manage.py runserver 0.0.0.0:4009
CMD flask run -h 0.0.0.0 -p 4010
=== compose.yml
services:
  a:
    entrypoint: ["uvicorn", "--host", "$HOST", "--port", "4011"]
"#,
        &[
            "?:4001",
            "?:4002",
            "?:4003",
            "public :8000",
            "public :3000",
            "local socket",
            "local 127.0.0.1:4005",
            "public 0.0.0.0:4006",
            "public 0.0.0.0:4007",
            "local localhost:4008",
            "public 0.0.0.0:4009",
            "public 0.0.0.0:4010",
            "?:4011",
        ],
    );
    assert!(
        !out.contains("a.ts:2") && !out.contains("reportChange"),
        "{out}"
    );
    assert!(!out.contains("local 127.0.0.1:8000"), "{out}");
    assert!(out.find("public 0.0.0.0:4007") < out.find("local"), "{out}");
}

#[test]
fn unrelated_yaml_is_quiet() {
    let p = project(
        "=== a.yaml\nservice:\n  port: 80\n=== k8s/application-web.yaml\nkind: Service\nspec:\n  type: NodePort\n  ports:\n  - nodePort: 30001\n    port: 80\n  - port: 81\n    nodePort: 30002\n",
    );
    p.write("lock.yaml", "x: y\n".repeat(300_000));
    p.write("min.yml", format!("a: {}\n", "b".repeat(9000)));
    let out = p.engine().surface(500).unwrap();
    assert!(
        !out.contains("fully read") && !out.contains("random"),
        "{out}"
    );
    assert!(out.contains("30001") && out.contains("30002"), "{out}");
}

#[test]
fn actix_scopes_reach_their_routes() {
    let out = check(
        r#"=== src/main.rs
use actix_web::{get, web, App};
mod users;
#[get("/hello")]
async fn hello() {}
#[get("/top")]
async fn top() {}
fn start() {
    App::new().service(top).service(
        web::scope("/api")
            .service(hello)
            .service(web::resource("/res").route(web::get().to(res)))
            .service(web::resource("/any").to(any))
            .service(web::scope("/deep").route("/x", web::get().to(x)))
            .configure(users::config),
    );
}
=== src/users.rs
use actix_web::web;
pub fn config(cfg: &mut web::ServiceConfig) {
    cfg.route("/list", web::get().to(list)).service(web::resource("/one").route(web::put().to(one)));
}
"#,
        &[
            "GET /api/hello -> hello",
            "GET /top -> top",
            "GET /api/res -> res",
            "ANY /api/any -> any",
            "GET /api/deep/x -> x",
            "GET /api/list -> list",
            "PUT /api/one -> one",
        ],
    );
    assert_eq!(out.matches(" -> ").count(), 7, "{out}");
}

#[test]
fn more_mounts() {
    let out = check(
        r#"=== urls.py
from django.urls import path, include
extra = [path("x/", views.x)]
urlpatterns = [path("a/", include(extra)), path("b/", include([path("y/", views.y)]))]
=== main.rs
use axum::{Router, routing::get};
fn users() -> Router { Router::new().route("/u", get(u)) }
fn main() { let app = Router::new().merge(users()).nest("/v1", Router::new().merge(users())); }
=== fast.js
const fast = require('fastify')()
async function plugin(api, opts) { api.get('/p', p) }
fast.register(plugin, { prefix: '/v2' })
"#,
        &[
            "ANY /a/x/",
            "ANY /b/y/",
            "GET /u ->",
            "GET /v1/u",
            "GET /v2/p",
        ],
    );
    assert_eq!(out.matches(" -> ").count(), 5, "{out}");
}

#[test]
fn a_required_read_counts_despite_a_fallback_elsewhere() {
    let out = check(
        "=== .env\nX=1\n=== a.js\nconst a = process.env.NEED\nconst b = process.env.NEED || 'x'\nprocess.env.SOFT ||= 'y'\nprocess.env.WRITTEN = 'z'\n",
        &["NEED (not in .env)"],
    );
    assert_eq!(out.matches("not in").count(), 1, "{out}");
}
