package com.nishanth_kj.ride;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.TreeMap;

/** A small web server for the tests: Android's compiler doesn't offer the one in the JDK. */
final class TestServer {
    interface Handler {
        void handle(Exchange x) throws Exception;
    }

    /** One request and its answer. Every answer closes the connection. */
    static final class Exchange {
        /** Path and query, as asked. */
        final String target;
        final OutputStream out;
        private final Map<String, String> asked = new TreeMap<>(String.CASE_INSENSITIVE_ORDER);
        private final StringBuilder answer = new StringBuilder();

        private Exchange(Socket s) throws IOException {
            BufferedReader in = new BufferedReader(new InputStreamReader(s.getInputStream(), StandardCharsets.ISO_8859_1));
            String first = in.readLine();
            if (first == null) throw new IOException("no request");
            target = first.split(" ")[1];
            for (String line = in.readLine(); line != null && !line.isEmpty(); line = in.readLine()) {
                int colon = line.indexOf(':');
                asked.put(line.substring(0, colon), line.substring(colon + 1).trim());
            }
            out = s.getOutputStream();
        }

        String header(String name) {
            return asked.get(name);
        }

        void add(String name, String value) {
            answer.append(name).append(": ").append(value).append("\r\n");
        }

        void send(int code, int length) throws IOException {
            String head = "HTTP/1.1 " + code + " Test\r\n" + answer + "Content-Length: " + length + "\r\nConnection: close\r\n\r\n";
            out.write(head.getBytes(StandardCharsets.ISO_8859_1));
            out.flush();
        }
    }

    private final ServerSocket socket;
    final String address;

    TestServer(Handler handler) throws IOException {
        socket = new ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"));
        address = "http://127.0.0.1:" + socket.getLocalPort();
        daemon(() -> {
            while (!socket.isClosed()) {
                try {
                    Socket s = socket.accept();
                    daemon(() -> {
                        try (Socket open = s) {
                            handler.handle(new Exchange(open));
                        } catch (Exception e) {
                            // the app went away, or the test cut the answer short
                        }
                    });
                } catch (IOException e) {
                    return; // stopped
                }
            }
        });
    }

    void stop() throws IOException {
        socket.close();
    }

    private static void daemon(Runnable r) {
        Thread t = new Thread(r, "test-server");
        t.setDaemon(true);
        t.start();
    }
}
