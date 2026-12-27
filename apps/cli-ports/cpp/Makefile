CXX      ?= c++
CXXFLAGS ?= -std=c++17 -O2 -Wall -Wextra

all: pbcli

pbcli: pbcli.cpp
	$(CXX) $(CXXFLAGS) -o pbcli pbcli.cpp

clean:
	rm -f pbcli
